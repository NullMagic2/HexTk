//! Module: hex_toolkit.tests.verify_gdk.g02.support
//! Purpose: Shared helpers of the gdk-g02 device batch: bounded event pumping, mapped windows,
//! device lookup by name and device descriptors for private managers.
//! Created: 2026-11-21
//! Architecture: Helpers drive a FakeSession (Xvfb or the dummy Xorg) through the public API;
//! every wait is bounded by PUMP_WAIT and pumps native events through the display manager.

use crate::fakes::FakeSession;
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_device::{
    GdkDevice, GdkDeviceDescriptor, GdkDeviceManager, GdkDeviceType, GdkDeviceWindow, GdkInputMode,
    GdkInputSource, GdkSeat,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const PUMP_WAIT: Duration = Duration::from_secs(3);
const PUMP_STEP: Duration = Duration::from_millis(5);

/// Translates native events through the manager until the condition holds or time runs out.
pub fn pump_until(session: &FakeSession, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + PUMP_WAIT;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        let _ = session.run(session.manager.event_get());
        std::thread::sleep(PUMP_STEP);
    }
}

/// Translates every native event that arrives within the given time.
pub fn pump_for(session: &FakeSession, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        let _ = session.run(session.manager.event_get());
        std::thread::sleep(PUMP_STEP);
    }
}

/// A shown toplevel that the server reports viewable.
pub fn shown_toplevel(session: &FakeSession, x: i32, y: i32, width: i32, height: i32) -> GdkWindow {
    let window = session.toplevel(x, y, width, height);
    session.run(window.show()).expect("toplevel shows");
    session
        .run(session.display.sync())
        .expect("server applies the map");
    assert!(
        pump_until(session, || session
            .run(window.is_visible())
            .unwrap_or(false)),
        "the toplevel becomes visible"
    );
    window
}

pub fn device_window(session: &FakeSession, window: &GdkWindow) -> GdkDeviceWindow {
    GdkDeviceWindow::new(
        &session.display.identity(),
        u64::from(window.native_window().id()),
    )
    .expect("device window identity")
}

/// The admitted device with the given XI2 name, among masters, slaves and floating devices.
pub fn device_named(session: &FakeSession, name: &str) -> Option<GdkDevice> {
    let manager = session.display.get_device_manager();
    [
        GdkDeviceType::Master,
        GdkDeviceType::Slave,
        GdkDeviceType::Floating,
    ]
    .into_iter()
    .flat_map(|kind| manager.list_devices(kind))
    .find(|device| device.get_name() == name)
}

/// A floating device description without axes or keys for private managers.
pub fn descriptor(name: &str, source: GdkInputSource) -> GdkDeviceDescriptor {
    GdkDeviceDescriptor {
        name: name.to_owned(),
        device_type: GdkDeviceType::Floating,
        source,
        mode: GdkInputMode::Disabled,
        has_cursor: false,
        vendor_id: None,
        product_id: None,
        num_touches: 0,
        axes: Vec::new(),
        keys: Vec::new(),
        pad: None,
    }
}

/// An ordered record of emitted signals shared by the handlers of one scenario.
#[derive(Clone, Default)]
pub struct SignalLog(Rc<RefCell<Vec<String>>>);

impl SignalLog {
    pub fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    /// Records device-manager added/changed/removed as "dm-KIND NAME".
    pub fn watch_manager(&self, manager: &GdkDeviceManager) {
        for (kind, log) in [
            ("added", self.clone()),
            ("changed", self.clone()),
            ("removed", self.clone()),
        ] {
            let record =
                move |device: &GdkDevice| log.push(format!("dm-{kind} {}", device.get_name()));
            match kind {
                "added" => manager.on_device_added(record),
                "changed" => manager.on_device_changed(record),
                _ => manager.on_device_removed(record),
            };
        }
    }

    /// Records seat device-added/removed as "seat-KIND NAME" with the given seat label.
    pub fn watch_seat(&self, seat: &GdkSeat, label: &str) {
        let (log, label_added) = (self.clone(), label.to_owned());
        seat.connect_device_added(move |device| {
            log.push(format!("{label_added}-added {}", device.get_name()));
        });
        let (log, label_removed) = (self.clone(), label.to_owned());
        seat.connect_device_removed(move |device| {
            log.push(format!("{label_removed}-removed {}", device.get_name()));
        });
    }

    /// Records "notify NAME PROPERTY" and the device's own "changed NAME".
    pub fn watch_device(&self, device: &GdkDevice) {
        let log = self.clone();
        device.on_notify(move |notification| {
            log.push(format!(
                "notify {} {:?}",
                notification.device.get_name(),
                notification.property
            ));
        });
        let log = self.clone();
        device.on_changed(move |device| log.push(format!("changed {}", device.get_name())));
    }
}
