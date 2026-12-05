//! Module: hex_toolkit.tests.verify_gtk.r09.support
//! Purpose: Share the gtk2-r09 helpers: the signal log in the probes' take() form, 0/1 flags,
//! and synthetic pointer, pinch, key, focus, crossing and scroll events for the master devices
//! of the runner's private Xvfb.
//! Created: 2026-11-29
//! Architecture: The probes (V/probes/gtk2-r09/*.c) feed hand-built events straight to their
//! controllers; these factories build the same events for HexTk. Nothing reaches the user's
//! display: the devices belong to the xvfb-run display the runner provides.

use crate::fixture::NativeFixture;
use hex_toolkit::gdk_device::GdkDevice;
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent, GdkScrollDirection,
    GdkTouchpadPhase,
};
use std::cell::RefCell;
use std::rc::Rc;

pub type Log = Rc<RefCell<Vec<String>>>;

/// The log as the probes' take(): ',' joined, "-" when empty; the log is emptied.
pub fn take(log: &Log) -> String {
    let rows = std::mem::take(&mut *log.borrow_mut());
    if rows.is_empty() {
        "-".to_owned()
    } else {
        rows.join(",")
    }
}

pub fn push(log: &Log, row: impl Into<String>) {
    log.borrow_mut().push(row.into());
}

pub fn flag(value: bool) -> u8 {
    u8::from(value)
}

/// GDK_NOTIFY_ANCESTOR, the crossing detail of the probes' streams.
const NOTIFY_ANCESTOR: u32 = 0;
const KEY_TIME: u32 = 300;
const CROSSING_TIME: u32 = 400;
const MOTION_TIME: u32 = 410;

/// The master devices of the runner's Xvfb and event factories for them.
pub struct Input {
    _fixture: NativeFixture,
    pub pointer: GdkDevice,
    pub keyboard: GdkDevice,
}

impl Input {
    pub fn open() -> Self {
        let fixture = NativeFixture::open();
        let seat = fixture.display().get_default_seat().expect("default seat");
        let pointer = seat.get_pointer().expect("master pointer");
        let keyboard = seat.get_keyboard().expect("master keyboard");
        Self {
            _fixture: fixture,
            pointer,
            keyboard,
        }
    }

    fn event(&self, kind: GdkEventType, payload: GdkEventPayload) -> GdkEvent {
        let mut event = GdkEvent::new(kind);
        event.set_payload(payload).unwrap();
        event.set_device(Some(self.pointer.clone())).unwrap();
        event.set_source_device(&self.pointer).unwrap();
        event
    }

    /// A button 1 event.
    pub fn button(&self, kind: GdkEventType, x: f64, y: f64, time: u32, state: u32) -> GdkEvent {
        let pointer = pointer(x, y, time, state);
        self.event(kind, GdkEventPayload::Button { pointer, button: 1 })
    }

    pub fn motion(&self, x: f64, y: f64, time: u32, state: u32) -> GdkEvent {
        let pointer = pointer(x, y, time, state);
        self.event(
            GdkEventType::MotionNotify,
            GdkEventPayload::Motion {
                pointer,
                is_hint: false,
            },
        )
    }

    /// A two-finger touchpad pinch at (20, 20).
    pub fn pinch(&self, phase: GdkTouchpadPhase, angle: f64, scale: f64, time: u32) -> GdkEvent {
        self.event(
            GdkEventType::TouchpadPinch,
            GdkEventPayload::TouchpadPinch {
                pointer: pointer(20.0, 20.0, time, 0),
                phase,
                fingers: 2,
                delta: GdkEventPoint::default(),
                angle_delta: angle,
                scale,
            },
        )
    }

    pub fn crossing(&self, kind: GdkEventType, x: f64, y: f64) -> GdkEvent {
        self.event(
            kind,
            GdkEventPayload::Crossing {
                pointer: pointer(x, y, CROSSING_TIME, 0),
                subwindow: None,
                mode: 0,
                detail: NOTIFY_ANCESTOR,
                focus: false,
            },
        )
    }

    pub fn pointer_motion(&self, x: f64, y: f64) -> GdkEvent {
        self.motion(x, y, MOTION_TIME, 0)
    }

    /// A scroll at (10, 10).
    pub fn scroll(
        &self,
        direction: GdkScrollDirection,
        dx: f64,
        dy: f64,
        time: u32,
        stop: bool,
    ) -> GdkEvent {
        self.event(
            GdkEventType::Scroll,
            GdkEventPayload::Scroll {
                pointer: pointer(10.0, 10.0, time, 0),
                direction,
                delta: GdkEventPoint { x: dx, y: dy },
                is_stop: stop,
            },
        )
    }

    pub fn key(
        &self,
        kind: GdkEventType,
        keyval: u32,
        keycode: u16,
        state: u32,
        group: u8,
        modifier: bool,
    ) -> GdkEvent {
        let mut event = GdkEvent::new(kind);
        event
            .set_payload(GdkEventPayload::Key {
                time: KEY_TIME,
                state,
                keyval,
                hardware_keycode: keycode,
                group,
                is_modifier: modifier,
                text: Vec::new(),
            })
            .unwrap();
        event.set_device(Some(self.keyboard.clone())).unwrap();
        event.set_source_device(&self.keyboard).unwrap();
        event
    }

    pub fn focus(&self, in_: bool) -> GdkEvent {
        let mut event = GdkEvent::new(GdkEventType::FocusChange);
        event.set_payload(GdkEventPayload::Focus { in_ }).unwrap();
        event.set_device(Some(self.keyboard.clone())).unwrap();
        event
    }
}

pub fn pointer(x: f64, y: f64, time: u32, state: u32) -> GdkPointerEvent {
    GdkPointerEvent {
        time,
        position: GdkEventPoint { x, y },
        root: GdkEventPoint { x, y },
        state,
        axes: None,
        device: None,
    }
}
