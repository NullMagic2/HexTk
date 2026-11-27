//! Module: hex_toolkit.examples.notification_policy
//! Purpose: Show product suppression and an owned notification result.
//! Created: 2026-10-06
//! Architecture: Uses the public desktop API and local future context. The muted
//! product completes locally; this example does not request desktop presentation.

use hex_toolkit::desktop_notifications::{
    NotificationClient, NotificationPolicy, NotificationRequest, ProductId,
};
use hex_toolkit::MainContext;

fn main() {
    let product = ProductId::new("org.hex-toolkit.example")
        .expect("valid stable product identity");
    let policy = NotificationPolicy::new();
    policy.set_product_muted(&product, true);
    println!("Saved preference data: {}", policy.export_json()
        .expect("encode caller-owned preferences"));

    let client = NotificationClient::new(policy)
        .expect("create notification worker");
    let request = NotificationRequest::new(product, "Download complete".to_owned())
        .expect("prepare notification");
    let response = client.send(request).expect("submit notification");

    let context = MainContext::new();
    context.spawn_local(async move {
        println!("Notification outcome: {:?}", response.await);
    });
    context.iteration().expect("dispatch local response");
    client.request_shutdown();
}
