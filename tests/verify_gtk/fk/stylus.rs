//! Module: hex_toolkit.tests.verify_gtk.fk.stylus
//! Purpose: GtkGestureStylus proximity / down / motion / up and its stylus getters from a real
//! tablet tool on the dummy Xorg: dispatch, reentrancy and lifecycle against GTK 3.24.
//! Created: 2026-12-04
//! Architecture: XorgScene (xorg.rs) with the inputtest "Fake Pen stylus"; the tool appears once
//! the device's "Wacom Tool Type" (STYLUS) and "Wacom Serial IDs" (serial 4567, id 89) are set,
//! as GDK reads them (gdk_g02_tools). The phases repeat V/probes/fake-gtk/stylus.c
//! (probes/stylus.out): each signal prints the stylus getters read inside the handler.

use super::xorg::XorgScene;
use crate::fakes::FakeXorgDevice;
use hex_toolkit::gdk_device::{GdkAxisUse, GdkDeviceToolType};
use hex_toolkit::gdk_event::{GdkEventMask, GdkEventPoint};
use hex_toolkit::gesture::{Gesture, GestureStylus};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::WidgetState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/stylus.out");
const PEN_X: f64 = 20000.0;
const PEN_Y: f64 = 20000.0;
const PRESSURE_VALUATOR: usize = 4;
const STEP: Duration = Duration::from_millis(80);
const SIGNALS: [&str; 4] = ["proximity", "down", "motion", "up"];

type Log = Rc<RefCell<Vec<String>>>;

#[derive(Clone, Copy, PartialEq)]
enum Reenter {
    None,
    SelfDisconnect,
    DestroyIn(usize),
}

fn tool_type_number(tool_type: GdkDeviceToolType) -> i32 {
    match tool_type {
        GdkDeviceToolType::Unknown => 0,
        GdkDeviceToolType::Pen => 1,
        GdkDeviceToolType::Eraser => 2,
        GdkDeviceToolType::Brush => 3,
        GdkDeviceToolType::Pencil => 4,
        GdkDeviceToolType::Airbrush => 5,
        GdkDeviceToolType::Mouse => 6,
        GdkDeviceToolType::Lens => 7,
    }
}

/// The probe's on_signal line: coordinates, then the getters as read in the handler.
fn describe(gesture: &Gesture, point: &GdkEventPoint) -> String {
    let pressure = gesture.get_axis(GdkAxisUse::Pressure).ok().flatten();
    let axes = gesture
        .get_axes(&[GdkAxisUse::X, GdkAxisUse::Y, GdkAxisUse::Ignore])
        .ok()
        .flatten();
    let tool = gesture.get_device_tool();
    format!(
        "{:.1} {:.1}|pressure={}:{:.3} tool={}:{} axes={}:{:.1}",
        point.x,
        point.y,
        u8::from(pressure.is_some()),
        pressure.unwrap_or(-1.0),
        tool.as_ref().map_or(0, |tool| tool.get_serial()),
        tool.as_ref()
            .map_or(-1, |tool| tool_type_number(tool.get_tool_type())),
        u8::from(axes.is_some()),
        axes.as_ref()
            .and_then(|axes| axes.first())
            .copied()
            .unwrap_or(-1.0)
    )
}

struct Probe {
    diagnosis: RefCell<String>,
    scene: XorgScene,
    log: Log,
    phase: Rc<RefCell<String>>,
}

impl Probe {
    fn pen_at(&self, x: f64, y: f64, pressure: f64) {
        self.scene.device(FakeXorgDevice::PenStylus, |pen| {
            pen.motion(true, &[(0, x), (1, y), (PRESSURE_VALUATOR, pressure)])
        });
    }

    fn button(&self, pressed: bool) {
        self.scene
            .device(FakeXorgDevice::PenStylus, |pen| pen.button(1, pressed));
    }

    /// hover, press, drag, release, hover (stylus.c stroke()).
    fn stroke(&self) {
        self.pen_at(PEN_X, PEN_Y, 0.0);
        self.scene.pump_for(STEP);
        self.pen_at(PEN_X + 2000.0, PEN_Y, 0.0);
        self.scene.pump_for(STEP);
        self.pen_at(PEN_X + 2000.0, PEN_Y, 400.0);
        self.button(true);
        self.scene.pump_for(STEP);
        self.pen_at(PEN_X + 4000.0, PEN_Y + 2000.0, 600.0);
        self.scene.pump_for(STEP);
        self.button(false);
        self.scene.pump_for(STEP);
        self.pen_at(PEN_X + 6000.0, PEN_Y + 2000.0, 0.0);
        self.scene.pump_for(STEP + STEP / 2);
    }

    fn phase(&self, name: &str) {
        *self.phase.borrow_mut() = name.to_owned();
    }

    fn idle(&self, gesture: &Gesture) {
        let axis = gesture.get_axis(GdkAxisUse::Pressure).ok().flatten();
        let tool = gesture.get_device_tool();
        self.log.borrow_mut().push(format!(
            "{} idle|axis={} tool={}",
            self.phase.borrow(),
            u8::from(axis.is_some()),
            u8::from(tool.is_some())
        ));
    }

    /// A window whose drawing area carries a stylus gesture with the probe's handlers.
    fn setup(&self, second: bool, reenter: Reenter) -> (GestureStylus, WidgetState) {
        let made: RefCell<Option<GestureStylus>> = RefCell::new(None);
        let (window, area) = self.scene.window(|window, area| {
            // stylus.c adds pointer motion, button and proximity events to its area.
            let events = GdkEventMask::POINTER_MOTION
                .union(GdkEventMask::BUTTON_PRESS)
                .union(GdkEventMask::BUTTON_RELEASE)
                .union(GdkEventMask::PROXIMITY_IN)
                .union(GdkEventMask::PROXIMITY_OUT);
            area.widget().set_events(events).unwrap();
            let stylus = GestureStylus::new(&area.widget()).unwrap();
            let gesture = stylus.gesture();
            for (index, name) in SIGNALS.iter().enumerate() {
                let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
                let (log, phase, slot) = (self.log.clone(), self.phase.clone(), own.clone());
                let (weak, toplevel) = (gesture.clone(), window.widget());
                let handler = move |point: &GdkEventPoint| {
                    let line = describe(&weak, point);
                    log.borrow_mut()
                        .push(format!("{} {name} {line}", phase.borrow()));
                    if reenter == Reenter::SelfDisconnect {
                        if let Some(id) = slot.take() {
                            weak.disconnect(id);
                        }
                    }
                    if reenter == Reenter::DestroyIn(index) && !toplevel.is_destroyed() {
                        toplevel.destroy();
                        log.borrow_mut()
                            .push(format!("{} destroyed in {name}", phase.borrow()));
                    }
                };
                let id = match index {
                    0 => gesture.connect_stylus_proximity(handler),
                    1 => gesture.connect_stylus_down(handler),
                    2 => gesture.connect_stylus_motion(handler),
                    _ => gesture.connect_stylus_up(handler),
                };
                own.set(Some(id));
                if second {
                    let (log, phase) = (self.log.clone(), self.phase.clone());
                    let counter = move |_: &GdkEventPoint| {
                        log.borrow_mut()
                            .push(format!("{} {name} second-handler", phase.borrow()));
                    };
                    match index {
                        0 => gesture.connect_stylus_proximity(counter),
                        1 => gesture.connect_stylus_down(counter),
                        2 => gesture.connect_stylus_motion(counter),
                        _ => gesture.connect_stylus_up(counter),
                    };
                }
            }
            made.replace(Some(stylus));
        });
        if self.diagnosis.borrow().is_empty() {
            *self.diagnosis.borrow_mut() = self.scene.diagnose(&window, &area);
        }
        (made.take().expect("the gesture was made"), window.widget())
    }

    fn teardown(&self, toplevel: &WidgetState) {
        if !toplevel.is_destroyed() {
            toplevel.destroy();
            self.scene.pump_for(Duration::from_millis(100));
        }
    }

    fn set_tool(&self, serial: &str) {
        let name = FakeXorgDevice::PenStylus.name();
        let xorg = &self.scene.xorg;
        xorg.tool_ok(
            "xinput",
            &["set-prop", name, "--type=atom", "Wacom Tool Type", "STYLUS"],
        );
        xorg.tool_ok(
            "xinput",
            &[
                "set-prop",
                name,
                "--type=int",
                "--format=32",
                "Wacom Serial IDs",
                "1",
                "2",
                "3",
                serial,
                "89",
            ],
        );
        self.scene.pump_for(Duration::from_millis(300));
    }
}

fn run() -> (Vec<String>, String) {
    let scene = XorgScene::start(&[
        FakeXorgDevice::Keyboard,
        FakeXorgDevice::Mouse,
        FakeXorgDevice::PenStylus,
    ]);
    let probe = Probe {
        diagnosis: RefCell::default(),
        scene,
        log: Rc::default(),
        phase: Rc::default(),
    };

    probe.phase("notool");
    let (stylus, top) = probe.setup(false, Reenter::None);
    probe.stroke();
    probe.idle(&stylus.gesture());
    probe.teardown(&top);

    probe.set_tool("4567");

    probe.phase("live");
    let (stylus, top) = probe.setup(false, Reenter::None);
    probe.stroke();
    probe.idle(&stylus.gesture());
    probe.teardown(&top);

    probe.phase("selfdisconnect");
    let (_stylus, top) = probe.setup(true, Reenter::SelfDisconnect);
    probe.stroke();
    probe.phase("selfdisconnect-again");
    probe.stroke();
    probe.teardown(&top);

    for (index, name) in SIGNALS.iter().enumerate() {
        probe.phase(&format!("destroy-in-{name}"));
        let (stylus, top) = probe.setup(false, Reenter::DestroyIn(index));
        probe.stroke();
        probe.teardown(&top);
        probe.phase(&format!("destroy-in-{name}-after"));
        probe.stroke();
        probe.idle(&stylus.gesture());
    }

    probe.phase("after-destroy");
    let (stylus, top) = probe.setup(false, Reenter::None);
    probe.teardown(&top);
    probe.stroke();
    probe.idle(&stylus.gesture());

    // GTK frees the gesture with its last reference; a HexTk widget owns its controllers, so
    // the release is an explicit detach.
    probe.phase("gesture-dropped");
    let (stylus, top) = probe.setup(false, Reenter::None);
    assert!(matches!(stylus.controller().detach(), Ok(true)));
    drop(stylus);
    probe.stroke();
    probe
        .log
        .borrow_mut()
        .push("gesture-dropped|done".to_owned());
    probe.teardown(&top);

    probe.set_tool("9999");
    probe.phase("eraser-tool-change");
    let (_stylus, top) = probe.setup(false, Reenter::None);
    probe.stroke();
    probe.teardown(&top);
    let trace = format!("{}{}", probe.diagnosis.take(), probe.scene.trace_summary());
    (probe.log.take(), trace)
}

#[test]
fn stylus_signals_and_getters_dispatch_reenter_and_end_like_gtk() {
    let (got, trace) = run();
    let want: Vec<&str> = TABLE
        .lines()
        .filter(|line| {
            !line.starts_with("pen source")
                && !line.starts_with("seat tool-added")
                && !line.starts_with("device tool-changed")
        })
        .collect();
    assert_eq!(got, want, "HexTk:\n{}\nevents:\n{trace}", got.join("\n"));
}
