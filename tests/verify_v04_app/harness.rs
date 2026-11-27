//! Module: hex_toolkit.tests.verify_v04_app.harness
//! Purpose: Drive applications on a private session bus with bounded waits.
//! Created: 2026-11-13
//! Architecture: Tests own their ApplicationRuntime and pump the application's main loop while
//! a second bus connection on a worker thread talks to it, so every exchange is a real
//! protocol round trip that cannot hang past DEADLINE.

use hex_toolkit::application::Application;
use hex_toolkit::desktop_bus::{BusMessage, BusMessageKind, BusValue, DesktopBusConnection};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Upper bound for one bus round trip or settle loop.
pub const DEADLINE: Duration = Duration::from_secs(10);
const PUMP_SLICE: Duration = Duration::from_millis(2);
/// Quiet period used to show that something did not happen.
pub const QUIET: Duration = Duration::from_millis(250);

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

/// A fresh, valid application id so tests never collide on the shared session bus.
pub fn unique_id(stem: &str) -> String {
    let serial = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    format!("org.hexverify.{stem}{serial}x{}", std::process::id())
}

/// GLib's object path for an id: dots become slashes, dashes become underscores.
pub fn path_for(id: &str) -> String {
    format!("/{}", id.replace('.', "/").replace('-', "_"))
}

/// Iterates the application's main loop (bus poll sources, tasks) until the condition holds.
pub fn pump_until(application: &Application, mut condition: impl FnMut() -> bool) -> bool {
    let main_loop = application.main_loop();
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        if condition() {
            return true;
        }
        let _ = main_loop.main_iteration_do(false);
        let _ = main_loop.context().iteration();
        std::thread::sleep(PUMP_SLICE);
    }
    condition()
}

/// Iterates the main loop for a fixed period.
pub fn pump_for(application: &Application, period: Duration) {
    let start = Instant::now();
    pump_until(application, || start.elapsed() >= period);
}

/// Runs job on a second session-bus connection in a worker thread while the application keeps
/// serving its own connection, then returns the job's result.
pub fn on_bus<T: Send + 'static>(
    application: &Application,
    job: impl FnOnce(&mut DesktopBusConnection) -> T + Send + 'static,
) -> T {
    let handle = std::thread::spawn(move || {
        let mut connection = DesktopBusConnection::connect_session().expect("session bus");
        job(&mut connection)
    });
    assert!(
        pump_until(application, || handle.is_finished()),
        "bus peer finished in time"
    );
    handle.join().expect("bus peer thread")
}

/// A method call from a second connection; the reply (or error reply) is returned.
pub fn call(
    connection: &mut DesktopBusConnection,
    destination: &str,
    path: &str,
    interface: &str,
    member: &str,
    body: Vec<BusValue>,
) -> BusMessage {
    connection
        .call(destination, path, interface, member, body)
        .expect("call transport")
}

pub fn error_name(message: &BusMessage) -> Option<&str> {
    (message.kind == BusMessageKind::Error)
        .then_some(message.error_name.as_deref())
        .flatten()
}
