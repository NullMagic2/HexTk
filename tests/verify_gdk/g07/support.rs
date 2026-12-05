//! Module: hex_toolkit.tests.verify_gdk.g07.support
//! Purpose: Shared helpers of gdk-g07: a HexTk session on a FakeRandrProxy display and a log
//! of the monitor, display and screen signals a RandR refresh emits.
//! Created: 2026-11-29
//! Architecture: Proxied owns the FakeX server, the proxy in front of it and a FakeSession on the
//! proxy display. announce injects one RandR event and handles the native queue up to a sync
//! whose reply the server sends after the injected event, so no fixed wait is involved.

use crate::fakes::{FakeSession, FakeX};
use crate::xproxy::{FakeEdid, FakeRandrEvent, FakeRandrProxy};
use hex_toolkit::gdk_desktop::{GdkMonitor, GdkNativeDesktopError};
use std::cell::RefCell;
use std::rc::Rc;

const MAX_SETTLE_EVENTS: usize = 512;

pub type Log = Rc<RefCell<Vec<String>>>;

/// Fields drop in order: the session closes before the proxy and the server stop.
pub struct Proxied {
    pub session: FakeSession,
    pub proxy: FakeRandrProxy,
    _server: FakeX,
}

impl Proxied {
    /// A 640x480 Xvfb behind a proxy that reports the subpixel order and EDID from the start.
    pub fn start(subpixel: u8, edid: Option<&FakeEdid>) -> Self {
        let server = FakeX::plain();
        let proxy = FakeRandrProxy::start(&server);
        proxy.set_subpixel(subpixel);
        proxy.set_edid(edid);
        let session = FakeSession::open_name(&proxy.name());
        Self {
            session,
            proxy,
            _server: server,
        }
    }

    pub fn monitor(&self) -> GdkMonitor {
        self.session
            .display
            .get_monitor(0)
            .expect("the proxied display has a monitor")
    }

    /// Subscribes the display to RandR events as GDK does at startup, then settles.
    pub fn watch(&self) {
        self.session
            .run(self.session.display.watch_output_changes())
            .expect("RandR events are selected");
        self.settle().expect("the queue settles");
    }

    /// Injects one event into the session's connection and handles what it causes.
    pub fn announce(&self, event: FakeRandrEvent) -> Result<(), GdkNativeDesktopError> {
        assert_eq!(
            self.proxy.notify(event),
            1,
            "the watching connection receives {event:?}"
        );
        self.settle()
    }

    /// Handles queued native events until none is left after a server round trip.
    pub fn settle(&self) -> Result<(), GdkNativeDesktopError> {
        let session = &self.session;
        let queues = session.manager.event_queues();
        session.run(session.display.sync())?;
        for _ in 0..MAX_SETTLE_EVENTS {
            session.context.iteration().expect("context iteration");
            if !session.run(session.display.has_pending())? {
                return Ok(());
            }
            session.run(session.display.translate_next_native(&queues))?;
        }
        panic!("native event queue did not settle");
    }

    /// Records the monitor's changed snapshots (layout, manufacturer, model) and the display
    /// and screen signals of later refreshes.
    pub fn log(&self) -> Log {
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let sink = log.clone();
        self.monitor().connect_changed(move |snapshot| {
            sink.borrow_mut().push(format!(
                "changed {:?} {:?} {:?}",
                snapshot.subpixel, snapshot.manufacturer, snapshot.model
            ));
        });
        let sink = log.clone();
        self.monitor().connect_invalidate(move |_| {
            sink.borrow_mut().push("invalidate".to_owned());
        });
        let display = &self.session.display;
        let sink = log.clone();
        display.connect_monitor_added(move |monitor| {
            sink.borrow_mut()
                .push(format!("added {:?}", monitor.get_model()));
        });
        let sink = log.clone();
        display.connect_monitor_removed(move |monitor| {
            sink.borrow_mut()
                .push(format!("removed {:?}", monitor.get_model()));
        });
        let screen = display.get_default_screen();
        let sink = log.clone();
        screen.connect_monitors_changed(move |_| {
            sink.borrow_mut().push("monitors-changed".to_owned());
        });
        let sink = log.clone();
        screen.connect_size_changed(move |_| {
            sink.borrow_mut().push("size-changed".to_owned());
        });
        log
    }
}

/// The log's lines since the last call.
pub fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}
