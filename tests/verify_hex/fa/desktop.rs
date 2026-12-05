//! Module: hex_toolkit.tests.verify_hex.fa.desktop
//! Purpose: Verify the final notification policy gate: a suppression committed by the daemon
//! while capability discovery is still on the wire stops Notify, and one committed during
//! Notify cannot revoke the already authorized send.
//! Created: 2026-12-02
//! Architecture: A scripted daemon owns the notification name on the runner's private bus and
//! mutates the shared policy from inside its own handler, so the client must hold no policy
//! lock across its socket calls or the exchange would stall past its bounded deadline.

use crate::hex_h06_support::{Answer, BusService, poll_until, strings, wait};
use hex_toolkit::desktop_bus::BusValue;
use hex_toolkit::desktop_notifications::{
    NotificationClient, NotificationError, NotificationOutcome, NotificationPolicy,
    NotificationRequest, NotificationSuppression, ProductId,
};
use std::time::{Duration, Instant};

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const NOTIFY_ID: u32 = 7;
const BUSY_WAIT: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(200);

fn product(name: &str) -> ProductId {
    ProductId::new(name).unwrap()
}

fn request(name: &str, summary: &str) -> NotificationRequest {
    NotificationRequest::new(product(name), summary.into()).unwrap()
}

fn admitted(
    client: &NotificationClient,
    request: NotificationRequest,
) -> Result<NotificationOutcome, NotificationError> {
    let deadline = Instant::now() + BUSY_WAIT;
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
fn suppression_during_discovery_stops_notify_but_cannot_revoke_an_authorized_send() {
    let policy = NotificationPolicy::new();
    let daemon_policy = policy.clone();
    let service = BusService::start(NOTIFICATIONS, move |call| match call.member.as_deref() {
        Some("GetCapabilities") => {
            daemon_policy.set_product_muted(&product("raced"), true);
            Answer::Return(vec![strings(&["body"])])
        }
        Some("Notify") => {
            daemon_policy.set_muted(true);
            Answer::Return(vec![BusValue::U32(NOTIFY_ID)])
        }
        _ => Answer::Error("org.freedesktop.DBus.Error.UnknownMethod"),
    });
    let members = || service.members();
    let client = NotificationClient::new(policy.clone()).unwrap();
    assert!(matches!(
        admitted(&client, request("raced", "muted mid-discovery")),
        Ok(NotificationOutcome::Suppressed(
            NotificationSuppression::ProductMuted
        ))
    ));
    std::thread::sleep(SETTLE);
    assert_eq!(
        members(),
        ["GetCapabilities"],
        "the daemon's late suppression won the final gate; no Notify was sent"
    );
    assert!(matches!(
        admitted(&client, request("other", "authorized")),
        Ok(NotificationOutcome::Accepted(_))
    ));
    assert!(
        members().iter().any(|member| member == "Notify"),
        "the authorized send reached the daemon"
    );
    let sent = members().len();
    assert!(matches!(
        admitted(&client, request("other", "after the global mute")),
        Ok(NotificationOutcome::Suppressed(
            NotificationSuppression::GlobalMuted
        ))
    ));
    std::thread::sleep(SETTLE);
    assert_eq!(
        members().len(),
        sent,
        "a muted policy answers locally before any further bus traffic"
    );
    client.request_shutdown();
    assert!(poll_until(|| client.try_join().unwrap()));
}
