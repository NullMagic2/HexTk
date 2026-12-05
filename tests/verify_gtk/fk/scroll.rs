//! Module: hex_toolkit.tests.verify_gtk.fk.scroll
//! Purpose: EventControllerScroll scroll-begin, scroll-end and decelerate from a real smooth-
//! scrolling trackpoint on the dummy Xorg: dispatch, reentrancy and lifecycle against GTK 3.24.
//! Created: 2026-12-04
//! Architecture: XorgScene (xorg.rs) with the inputtest "Fake TrackPoint" (GDK names it a
//! trackpoint) and "Fake mouse"; valuator 3 is "Rel Vert Scroll", 2 "Rel Horiz Scroll" (120
//! units per step). The phases repeat V/probes/fake-gtk/scroll.c (probes/scroll.out): GDK's
//! first valuator read after a slave switch has no delta and is a scroll stop, so a burst
//! starts with begin+end. Decelerate velocities come from event times: compared by sign and
//! within VELOCITY_TOLERANCE of GTK's.

use super::xorg::XorgScene;
use crate::fakes::FakeXorgDevice;
use hex_toolkit::drawing_area::DrawingArea;
use hex_toolkit::event_controller::{ControllerScrollFlags, EventControllerScroll};
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/scroll.out");
const SCROLL_UNITS: f64 = 15.0;
const VERTICAL_VALUATOR: usize = 3;
const HORIZONTAL_VALUATOR: usize = 2;
const STEP: Duration = Duration::from_millis(30);
const BURST_SETTLE: Duration = Duration::from_millis(400);
/// Kinetic velocity is units per second over GDK event times (ms): 30 ms steps under load.
const VELOCITY_TOLERANCE: f64 = 1.5;

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, line: String) {
        self.0.borrow_mut().push(line);
    }
}

struct Probe {
    diagnosis: RefCell<String>,
    scene: XorgScene,
    log: Log,
    phase: Rc<RefCell<&'static str>>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Begin {
    #[default]
    Plain,
    SelfDisconnect,
    Destroy,
}

impl Probe {
    fn scroll(&self, device: FakeXorgDevice, dx: f64, dy: f64) {
        let mut values = Vec::new();
        if dx != 0.0 {
            values.push((HORIZONTAL_VALUATOR, dx));
        }
        if dy != 0.0 {
            values.push((VERTICAL_VALUATOR, dy));
        }
        self.scene
            .device(device, |input| input.motion(false, &values));
    }

    fn burst(&self, device: FakeXorgDevice) {
        for _ in 0..3 {
            self.scroll(device, 0.0, SCROLL_UNITS);
            self.scene.pump_for(STEP);
        }
        self.scroll(device, SCROLL_UNITS, 0.0);
        self.scene.pump_for(STEP);
        self.scene.pump_for(BURST_SETTLE);
    }

    /// A fresh window with a scroll controller and the probe's handlers; the mouse then moves
    /// over the window (a slave switch, as in the probe).
    fn setup(
        &self,
        flags: ControllerScrollFlags,
        second: bool,
        begin: Begin,
    ) -> (EventControllerScroll, WidgetState) {
        let made: RefCell<Option<EventControllerScroll>> = RefCell::new(None);
        let (window, area) = self.scene.window(|window, area| {
            // scroll.c: gtk_widget_add_events (area, GDK_SMOOTH_SCROLL_MASK | GDK_SCROLL_MASK).
            let events = GdkEventMask::SMOOTH_SCROLL.union(GdkEventMask::SCROLL);
            area.widget().set_events(events).unwrap();
            made.replace(Some(self.controller(window, area, flags, second, begin)));
        });
        if self.diagnosis.borrow().is_empty() {
            *self.diagnosis.borrow_mut() = self.scene.diagnose(&window, &area);
        }
        let controller = made.take().expect("the controller was made");
        self.scene.device(FakeXorgDevice::Mouse, |mouse| {
            mouse.motion(false, &[(0, 20.0), (1, 20.0)])
        });
        self.scene.pump_for(Duration::from_millis(100));
        (controller, window.widget())
    }

    fn controller(
        &self,
        window: &Window,
        area: &DrawingArea,
        flags: ControllerScrollFlags,
        second: bool,
        begin: Begin,
    ) -> EventControllerScroll {
        let controller = EventControllerScroll::new(&area.widget(), flags).unwrap();
        let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
        let (log, phase, slot) = (self.log.clone(), self.phase.clone(), own.clone());
        let weak = controller.clone();
        let toplevel = window.widget();
        let id = controller.connect_scroll_begin(move |_| {
            log.push(format!("{} scroll-begin", phase.borrow()));
            match begin {
                Begin::SelfDisconnect => {
                    if let Some(id) = slot.take() {
                        weak.disconnect(id);
                    }
                }
                Begin::Destroy if !toplevel.is_destroyed() => {
                    toplevel.destroy();
                    log.push(format!("{} destroyed in scroll-begin", phase.borrow()));
                }
                _ => {}
            }
        });
        own.set(Some(id));
        if second {
            let (log, phase) = (self.log.clone(), self.phase.clone());
            controller.connect_scroll_begin(move |_| {
                log.push(format!("{} scroll-begin second-handler", phase.borrow()));
            });
        }
        let (log, phase) = (self.log.clone(), self.phase.clone());
        controller.connect_scroll(move |delta| {
            log.push(format!(
                "{} scroll {:.2} {:.2}",
                phase.borrow(),
                delta.x,
                delta.y
            ));
        });
        let (log, phase) = (self.log.clone(), self.phase.clone());
        controller.connect_scroll_end(move |_| log.push(format!("{} scroll-end", phase.borrow())));
        let (log, phase) = (self.log.clone(), self.phase.clone());
        controller.connect_decelerate(move |velocity| {
            log.push(format!(
                "{} decelerate {:.1} {:.1}",
                phase.borrow(),
                velocity.x,
                velocity.y
            ));
        });
        controller
    }

    fn teardown(&self, toplevel: &WidgetState) {
        if !toplevel.is_destroyed() {
            toplevel.destroy();
            self.scene.pump_for(Duration::from_millis(100));
        }
    }

    fn phase(&self, name: &'static str) {
        *self.phase.borrow_mut() = name;
    }
}

fn run() -> (Vec<String>, String) {
    let scene = XorgScene::start(&[
        FakeXorgDevice::Keyboard,
        FakeXorgDevice::Mouse,
        FakeXorgDevice::TrackPoint,
    ]);
    let probe = Probe {
        diagnosis: RefCell::default(),
        scene,
        log: Log::default(),
        phase: Rc::new(RefCell::new("")),
    };
    let both = ControllerScrollFlags::BOTH_AXES;
    let kinetic = both.union(ControllerScrollFlags::KINETIC);
    let track = FakeXorgDevice::TrackPoint;

    probe.phase("mouse");
    let (_c, top) = probe.setup(both, false, Begin::Plain);
    probe.burst(FakeXorgDevice::Mouse);
    probe.teardown(&top);

    probe.phase("live");
    let (_c, top) = probe.setup(both, false, Begin::Plain);
    probe.burst(track);
    probe.phase("live-again");
    probe.burst(track);
    probe.teardown(&top);

    probe.phase("kinetic");
    let (_c, top) = probe.setup(kinetic, false, Begin::Plain);
    probe.burst(track);
    probe.teardown(&top);

    probe.phase("selfdisconnect");
    let (_c, top) = probe.setup(both, true, Begin::SelfDisconnect);
    probe.burst(track);
    probe.teardown(&top);

    // The probe's handler disconnects itself on its first call in this phase too; the
    // next burst on the same controller reaches only the second handler.
    probe.phase("selfdisconnect-new");
    let (_c, top) = probe.setup(both, true, Begin::SelfDisconnect);
    probe.burst(track);
    probe.phase("selfdisconnect-new-again");
    probe.burst(track);
    probe.teardown(&top);

    probe.phase("destroy-in-begin");
    let (c, top) = probe.setup(both, false, Begin::Destroy);
    probe.burst(track);
    probe.phase("destroy-in-begin-after");
    probe.burst(track);
    drop(c);
    probe.teardown(&top);

    probe.phase("after-destroy");
    let (c, top) = probe.setup(both, false, Begin::Plain);
    probe.teardown(&top);
    probe.burst(track);
    drop(c);

    // GTK frees the controller with its last reference; a HexTk widget owns its controllers,
    // so the release is an explicit detach.
    probe.phase("dropped");
    let (c, top) = probe.setup(both, false, Begin::Plain);
    assert!(matches!(c.controller().detach(), Ok(true)));
    drop(c);
    probe.burst(track);
    probe.log.push("dropped|done".to_owned());
    probe.teardown(&top);

    probe.phase("reset");
    let (c, top) = probe.setup(kinetic, false, Begin::Plain);
    probe.scroll(track, 0.0, SCROLL_UNITS);
    probe.scene.pump_for(Duration::from_millis(50));
    c.controller().reset().unwrap();
    probe.log.push("reset|called".to_owned());
    probe.scene.pump_for(Duration::from_millis(50));
    probe.scroll(track, 0.0, SCROLL_UNITS);
    probe.scene.pump_for(Duration::from_millis(200));
    probe.teardown(&top);
    let trace = format!("{}{}", probe.diagnosis.take(), probe.scene.trace_summary());
    (probe.log.0.take(), trace)
}

fn velocity(line: &str) -> Option<(f64, f64)> {
    let rest = line.split(" decelerate ").nth(1)?;
    let mut values = rest.split(' ').map(|value| value.parse::<f64>().ok());
    Some((values.next()??, values.next()??))
}

fn same(got: &str, want: &str) -> bool {
    match (velocity(got), velocity(want)) {
        (Some((gx, gy)), Some((wx, wy))) => {
            got.split(" decelerate ").next() == want.split(" decelerate ").next()
                && (gx - wx).abs() <= VELOCITY_TOLERANCE
                && (gy - wy).abs() <= VELOCITY_TOLERANCE
                && gx.signum() == wx.signum()
                && gy.signum() == wy.signum()
        }
        _ => got == want,
    }
}

#[test]
fn trackpoint_scroll_begin_end_and_decelerate_dispatch_reenter_and_end_like_gtk() {
    let (got, trace) = run();
    let want: Vec<&str> = TABLE
        .lines()
        .filter(|line| !line.starts_with("device "))
        .collect();
    let matches =
        got.len() == want.len() && got.iter().zip(&want).all(|(got, want)| same(got, want));
    assert!(
        matches,
        "HexTk:\n{}\nGTK:\n{}\nevents:\n{trace}",
        got.join("\n"),
        want.join("\n")
    );
}
