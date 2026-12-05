//! Module: hex_toolkit.tests.verify_gtk.r04.handlebox
//! Purpose: Check GtkHandleBox against GTK 3.24: typed setters in every phase, and a real handle
//! drag (detach, snap back, far release) with class handlers before signal handlers, no
//! child-detached notify, handlers removing the child or destroying the box, nothing after destroy.
//! Created: 2026-11-27
//! Architecture: Rows come from probes/handlebox.out (V/probes/gtk2-r04/handlebox.c, which drags
//! with XTest on its Xvfb). The test drags with xdotool on the runner's Xvfb over its own windows,
//! waiting on each step's effect (detached state or a logged emission), not fixed delays; the
//! box holds a 40x30 child "c" at the window origin, the handle strip being its left 10 pixels.

use crate::fixture::on_scenario_stack;
use crate::gtk_r04_support::{KEY_FIELDS, Steps, destroyed_or};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::handle_box::{HandleBox, HandleBoxChildEvent, HandleBoxClass, HandleBoxPosition};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/handlebox.out");
const SETTLE: Duration = Duration::from_millis(60);
const CHILD_WIDTH: i32 = 40;
const CHILD_HEIGHT: i32 = 30;
/// Pointer offsets from the box origin: inside the handle, far away, farther, and a release
/// spot, as the probe moves.
const HANDLE: (i32, i32) = (5, 5);
const FAR: (i32, i32) = (200, 150);
const FARTHER: (i32, i32) = (230, 170);
const MOVED: (i32, i32) = (300, 300);
/// Terminal destroy: a destroyed handle box refuses every setter and notifies nothing (GTK's
/// disposed box takes them).
const DESTROYED_ROWS: [(&str, &str); 1] = [(
    "setters",
    "0 0[] 0[] 0[] 0[] 0[] shadow:2 2[] 2[] 2[] 2[] snap:-1 -1[] -1[] -1[] -1[] -1[] \
     detached:0 []",
)];

type Log = Rc<RefCell<Vec<String>>>;

struct LogBox(Log);

impl HandleBoxClass for LogBox {
    fn child_attached(&self, _: &HandleBox, event: &HandleBoxChildEvent) {
        let name = event.child.widget_state().get_name().to_string();
        self.0.borrow_mut().push(format!("class:attached({name})"));
    }

    fn child_detached(&self, _: &HandleBox, event: &HandleBoxChildEvent) {
        let name = event.child.widget_state().get_name().to_string();
        self.0.borrow_mut().push(format!("class:detached({name})"));
    }
}

fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool on the runner's Xvfb");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

struct Row {
    hb: HandleBox,
    log: Log,
    steps: Steps,
    origin: (i32, i32),
}

impl Row {
    fn step(&mut self, value: impl std::fmt::Display) {
        let log = std::mem::take(&mut *self.log.borrow_mut()).join(",");
        self.steps.add(format!("{value}[{log}]"));
        self.steps.take();
    }

    fn detached(&self) -> u8 {
        u8::from(self.hb.get_child_detached())
    }

    /// Moves the pointer by XTEST and waits until the box's detached state is the expected one
    /// (the move's own effect), bounded by the scene deadline.
    fn move_to(&self, scene: &Scene, offset: (i32, i32), detached: Option<bool>) {
        let (x, y) = (self.origin.0 + offset.0, self.origin.1 + offset.1);
        xdotool(&["mousemove", &x.to_string(), &y.to_string()]);
        match detached {
            Some(expected) => {
                scene.settle_until(|| self.hb.get_child_detached() == expected);
            }
            None => scene.settle_for(SETTLE),
        }
    }

    fn button(&self, scene: &Scene, press: bool) {
        xdotool(&[if press { "mousedown" } else { "mouseup" }, "1"]);
        scene.settle_for(SETTLE);
    }
}

fn kid() -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some("c")).unwrap();
    widget.set_size_request(CHILD_WIDTH, CHILD_HEIGHT).unwrap();
    widget.show().unwrap();
    OwnedWidget::new(widget)
}

fn build(scene: &Scene, phase: Phase, watch_detached: bool) -> (Row, crate::sweep::Placed) {
    let log: Log = Rc::default();
    let hb = HandleBox::with_class(Rc::new(LogBox(log.clone()))).unwrap();
    hb.add(&kid()).unwrap();
    let sink = log.clone();
    hb.connect_child_attached(move |event| {
        let name = event.child.widget_state().get_name().to_string();
        sink.borrow_mut().push(format!("sig:attached({name})"));
    });
    if watch_detached {
        let sink = log.clone();
        hb.connect_child_detached(move |event| {
            let name = event.child.widget_state().get_name().to_string();
            sink.borrow_mut().push(format!("sig:detached({name})"));
        });
    }
    let sink = log.clone();
    hb.widget().connect_notify(None, move |event| {
        if event.name == "child-detached" {
            sink.borrow_mut().push("notify:child-detached".to_owned());
        }
    });
    let placed = scene.place(&OwnedWidget::new(hb.clone()), phase);
    scene.settle_for(SETTLE);
    let origin = {
        let a = hb.widget().allocation();
        (a.x.max(0), a.y.max(0))
    };
    log.borrow_mut().clear();
    let row = Row {
        steps: Steps::new(Some(Notes::watch(&hb.widget()))),
        hb,
        log,
        origin,
    };
    (row, placed)
}

fn position_number(position: HandleBoxPosition) -> i32 {
    match position {
        HandleBoxPosition::Left => 0,
        HandleBoxPosition::Right => 1,
        HandleBoxPosition::Top => 2,
        HandleBoxPosition::Bottom => 3,
    }
}

fn shadow_number(shadow: FrameShadowType) -> i32 {
    match shadow {
        FrameShadowType::None => 0,
        FrameShadowType::In => 1,
        FrameShadowType::Out => 2,
        FrameShadowType::EtchedIn => 3,
        FrameShadowType::EtchedOut => 4,
    }
}

fn setters(row: &mut Row) -> String {
    let hb = row.hb.clone();
    let mut out = vec![position_number(hb.get_handle_position()).to_string()];
    for position in [
        HandleBoxPosition::Right,
        HandleBoxPosition::Right,
        HandleBoxPosition::Top,
        HandleBoxPosition::Bottom,
        HandleBoxPosition::Left,
    ] {
        let _ = hb.set_handle_position(position);
        let names = row.steps.take();
        out.push(format!(
            "{}{names}",
            position_number(hb.get_handle_position())
        ));
    }
    out.push(format!("shadow:{}", shadow_number(hb.get_shadow_type())));
    for shadow in [
        FrameShadowType::In,
        FrameShadowType::In,
        FrameShadowType::None,
        FrameShadowType::Out,
    ] {
        let _ = hb.set_shadow_type(shadow);
        let names = row.steps.take();
        out.push(format!("{}{names}", shadow_number(hb.get_shadow_type())));
    }
    let snap = |hb: &HandleBox| hb.get_snap_edge().map_or(-1, position_number);
    out.push(format!("snap:{}", snap(&hb)));
    for edge in [
        Some(HandleBoxPosition::Top),
        Some(HandleBoxPosition::Top),
        None,
        None,
        Some(HandleBoxPosition::Bottom),
    ] {
        hb.set_snap_edge(edge);
        let names = row.steps.take();
        out.push(format!("{}{names}", snap(&hb)));
    }
    out.push(format!("detached:{}", row.detached()));
    out.push("[]".to_owned());
    out.join(" ")
}

#[test]
fn handle_box_setters_take_repeated_and_unset_writes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("handle box setters");
        for phase in Phase::ALL {
            let (mut row, placed) = build(&scene, phase, true);
            let got = setters(&mut row);
            drop(placed);
            let gtk = table.want(&format!("{}|setters", phase.label()));
            let want = if phase == Phase::Destroyed {
                destroyed_or(&DESTROYED_ROWS, "setters", gtk)
            } else {
                gtk
            };
            sweep.check("setters", phase.label(), got.as_str(), want);
        }
        sweep.finish();
    });
}

/// Drags the handle out, releases far and destroys the detached box: class handler first, no
/// child-detached notify, nothing after the destroy.
#[test]
fn handle_box_drag_detaches_and_stays_detached_after_a_far_release_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (mut row, placed) = build(&scene, Phase::Mapped, true);
        row.move_to(&scene, HANDLE, None);
        row.button(&scene, true);
        let now = format!("press:{}", row.detached());
        row.step(now);
        row.move_to(&scene, FAR, Some(true));
        let now = format!("far:{}", row.detached());
        row.step(now);
        row.button(&scene, false);
        let now = format!("release:{}", row.detached());
        row.step(now);
        row.move_to(&scene, MOVED, None);
        let now = format!("moved:{}", row.detached());
        row.step(now);
        row.hb.widget().destroy();
        scene.settle_for(SETTLE);
        let now = format!("destroy:{}", row.detached());
        row.step(now);
        drop(placed);
        let got = std::mem::replace(&mut row.steps, Steps::new(None)).finish();
        assert_eq!(
            got,
            table.want("mapped|detach_release"),
            "HandleBox detach [mapped]"
        );
    });
}

/// Drags the handle out, back within the snap tolerance, out again, releases far, then
/// destroys the detached box.
#[test]
fn handle_box_drag_detaches_snaps_back_and_stays_detached_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (mut row, placed) = build(&scene, Phase::Mapped, true);
        row.move_to(&scene, HANDLE, None);
        row.button(&scene, true);
        let now = format!("press:{}", row.detached());
        row.step(now);
        row.move_to(&scene, FAR, Some(true));
        let now = format!("far:{}", row.detached());
        row.step(now);
        row.move_to(&scene, FARTHER, None);
        let now = format!("farther:{}", row.detached());
        row.step(now);
        row.move_to(&scene, HANDLE, Some(false));
        let now = format!("back:{}", row.detached());
        row.step(now);
        row.move_to(&scene, FAR, Some(true));
        let now = format!("again:{}", row.detached());
        row.step(now);
        row.button(&scene, false);
        let now = format!("release:{}", row.detached());
        row.step(now);
        row.move_to(&scene, MOVED, None);
        let now = format!("moved:{}", row.detached());
        row.step(now);
        row.hb.widget().destroy();
        scene.settle_for(SETTLE);
        let now = format!("destroy:{}", row.detached());
        row.step(now);
        drop(placed);
        let got = std::mem::replace(&mut row.steps, Steps::new(None)).finish();
        assert_eq!(got, table.want("mapped|drag"), "HandleBox drag [mapped]");
    });
}

#[test]
fn handle_box_detach_handler_removing_the_child_leaves_it_attached_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (mut row, placed) = build(&scene, Phase::Mapped, false);
        let sink = row.log.clone();
        let weak = row.hb.downgrade();
        row.hb.connect_child_detached(move |event| {
            sink.borrow_mut().push("remove".to_owned());
            if let Some(hb) = weak.upgrade() {
                let _ = hb.remove(&event.child);
            }
        });
        let sink = row.log.clone();
        row.hb.connect_child_detached(move |event| {
            let name = event.child.widget_state().get_name().to_string();
            sink.borrow_mut().push(format!("sig:detached({name})"));
        });
        row.move_to(&scene, HANDLE, None);
        row.button(&scene, true);
        let log = row.log.clone();
        let (x, y) = (row.origin.0 + FAR.0, row.origin.1 + FAR.1);
        xdotool(&["mousemove", &x.to_string(), &y.to_string()]);
        scene.settle_until(|| log.borrow().iter().any(|e| e.starts_with("sig:detached")));
        scene.settle_for(SETTLE);
        let child = if row.hb.child().is_some() {
            "child"
        } else {
            "empty"
        };
        let now = format!("far:{}/{child}", row.detached());
        row.step(now);
        row.button(&scene, false);
        let now = format!("release:{}", row.detached());
        row.step(now);
        drop(placed);
        let got = std::mem::replace(&mut row.steps, Steps::new(None)).finish();
        assert_eq!(
            got,
            table.want("mapped|reenter_remove"),
            "HandleBox child-detached handler removing the child"
        );
    });
}

#[test]
fn handle_box_detach_handler_destroying_the_box_ends_the_drag_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (mut row, placed) = build(&scene, Phase::Mapped, true);
        let sink = row.log.clone();
        let weak = row.hb.downgrade();
        row.hb.connect_child_detached(move |_| {
            sink.borrow_mut().push("destroy".to_owned());
            if let Some(hb) = weak.upgrade() {
                hb.widget().destroy();
            }
        });
        row.move_to(&scene, HANDLE, None);
        row.button(&scene, true);
        let log = row.log.clone();
        let (x, y) = (row.origin.0 + FAR.0, row.origin.1 + FAR.1);
        xdotool(&["mousemove", &x.to_string(), &y.to_string()]);
        scene.settle_until(|| log.borrow().iter().any(|e| e == "destroy"));
        scene.settle_for(SETTLE);
        row.step("far");
        row.button(&scene, false);
        row.step("release");
        drop(placed);
        let got = std::mem::replace(&mut row.steps, Steps::new(None)).finish();
        assert_eq!(
            got,
            table.want("mapped|reenter_destroy"),
            "HandleBox child-detached handler destroying the box"
        );
    });
}
