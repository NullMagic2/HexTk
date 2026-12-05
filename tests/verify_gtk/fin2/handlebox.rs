//! Module: hex_toolkit.tests.verify_gtk.fin2.handlebox
//! Purpose: Check GtkHandleBox's child-attached class handler and signal against GTK 3.24 through
//! a real handle drag that snaps back: a handler removing the child or destroying the box during
//! the attach, a handler disconnecting itself, and a snap back after the child was removed while
//! detached (no child, no attach).
//! Created: 2026-12-02
//! Architecture: Rows come from probes/hbattach.out (V/probes/fin-gtk2/hbattach.c, the gtk2-r04
//! handlebox.c harness). The test drags with xdotool on the runner's Xvfb over its own windows,
//! waiting on each step's effect; the box holds a 40x30 child "c" at the window origin, the
//! handle strip being its left 10 pixels.

use crate::fixture::on_scenario_stack;
use crate::gtk_r04_support::{KEY_FIELDS, Steps};
use crate::sweep::{Phase, ProbeTable, Scene};
use hex_toolkit::handle_box::{HandleBox, HandleBoxChildEvent, HandleBoxClass};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/hbattach.out");
const SETTLE: Duration = Duration::from_millis(60);
const CHILD_WIDTH: i32 = 40;
const CHILD_HEIGHT: i32 = 30;
/// Pointer offsets from the box origin: inside the handle and far away, as the probe moves.
const HANDLE: (i32, i32) = (5, 5);
const FAR: (i32, i32) = (200, 150);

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
    child: OwnedWidget,
    log: Log,
    steps: Steps,
    origin: (i32, i32),
}

impl Row {
    fn step(&mut self, value: impl std::fmt::Display) {
        let log = std::mem::take(&mut *self.log.borrow_mut()).join(",");
        self.steps.add(format!("{value}[{log}]"));
    }

    fn detached(&self) -> u8 {
        u8::from(self.hb.get_child_detached())
    }

    fn child(&self) -> &'static str {
        if self.hb.child().is_some() {
            "child"
        } else {
            "empty"
        }
    }

    /// Moves the pointer by XTEST and waits for the expected detached state (the move's own
    /// effect), bounded by the scene deadline, then lets the handlers settle.
    fn move_to(&self, scene: &Scene, offset: (i32, i32), detached: Option<bool>) {
        let (x, y) = (self.origin.0 + offset.0, self.origin.1 + offset.1);
        xdotool(&["mousemove", &x.to_string(), &y.to_string()]);
        if let Some(expected) = detached {
            scene.settle_until(|| self.hb.get_child_detached() == expected);
        }
        scene.settle_for(SETTLE);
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

/// A mapped LogBox with the probe's attached/detached signal handlers connected first.
fn build(scene: &Scene) -> (Row, crate::sweep::Placed) {
    let log: Log = Rc::default();
    let hb = HandleBox::with_class(Rc::new(LogBox(log.clone()))).unwrap();
    let child = kid();
    hb.add(&child).unwrap();
    let sink = log.clone();
    hb.connect_child_attached(move |event| {
        let name = event.child.widget_state().get_name().to_string();
        sink.borrow_mut().push(format!("sig:attached({name})"));
    });
    let sink = log.clone();
    hb.connect_child_detached(move |event| {
        let name = event.child.widget_state().get_name().to_string();
        sink.borrow_mut().push(format!("sig:detached({name})"));
    });
    let placed = scene.place(&OwnedWidget::new(hb.clone()), Phase::Mapped);
    scene.settle_for(SETTLE);
    let origin = {
        let a = hb.widget().allocation();
        (a.x.max(0), a.y.max(0))
    };
    log.borrow_mut().clear();
    let row = Row {
        hb,
        child,
        log,
        steps: Steps::new(None),
        origin,
    };
    (row, placed)
}

fn finish(row: Row, placed: crate::sweep::Placed, table: &ProbeTable, member: &str) {
    drop(placed);
    let got = row.steps.finish();
    assert_eq!(
        got,
        table.want(&format!("mapped|{member}")),
        "HandleBox {member}"
    );
}

#[test]
fn an_attach_handler_removing_the_child_leaves_an_empty_attached_box_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (mut row, placed) = build(&scene);
        let (sink, weak) = (row.log.clone(), row.hb.downgrade());
        row.hb.connect_child_attached(move |event| {
            sink.borrow_mut().push("remove".to_owned());
            if let Some(hb) = weak.upgrade() {
                let _ = hb.remove(&event.child);
            }
        });
        row.move_to(&scene, HANDLE, None);
        row.button(&scene, true);
        row.move_to(&scene, FAR, Some(true));
        let now = format!("far:{}", row.detached());
        row.step(now);
        row.move_to(&scene, HANDLE, Some(false));
        let now = format!("back:{}/{}", row.detached(), row.child());
        row.step(now);
        row.move_to(&scene, FAR, None);
        let now = format!("again:{}/{}", row.detached(), row.child());
        row.step(now);
        row.button(&scene, false);
        let now = format!("release:{}", row.detached());
        row.step(now);
        finish(row, placed, &table, "attach_remove");
    });
}

#[test]
fn an_attach_handler_destroying_the_box_ends_the_drag_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (mut row, placed) = build(&scene);
        let (sink, weak) = (row.log.clone(), row.hb.downgrade());
        row.hb.connect_child_attached(move |_| {
            sink.borrow_mut().push("destroy".to_owned());
            if let Some(hb) = weak.upgrade() {
                hb.widget().destroy();
            }
        });
        row.move_to(&scene, HANDLE, None);
        row.button(&scene, true);
        row.move_to(&scene, FAR, Some(true));
        row.step("far");
        let log = row.log.clone();
        let (x, y) = (row.origin.0 + HANDLE.0, row.origin.1 + HANDLE.1);
        xdotool(&["mousemove", &x.to_string(), &y.to_string()]);
        scene.settle_until(|| log.borrow().iter().any(|entry| entry == "destroy"));
        scene.settle_for(SETTLE);
        row.step("back");
        row.move_to(&scene, FAR, None);
        row.step("again");
        row.button(&scene, false);
        row.step("release");
        finish(row, placed, &table, "attach_destroy");
    });
}

#[test]
fn an_attach_handler_disconnecting_itself_runs_once_while_the_class_keeps_running_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (mut row, placed) = build(&scene);
        let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
        let (sink, slot, weak) = (row.log.clone(), own.clone(), row.hb.downgrade());
        let id = row.hb.connect_child_attached(move |_| {
            sink.borrow_mut().push("self-off".to_owned());
            if let (Some(hb), Some(id)) = (weak.upgrade(), slot.get()) {
                hb.disconnect(id);
            }
        });
        own.set(Some(id));
        row.move_to(&scene, HANDLE, None);
        row.button(&scene, true);
        for (label, offset, detached) in [
            ("far", FAR, true),
            ("back", HANDLE, false),
            ("again", FAR, true),
            ("back2", HANDLE, false),
        ] {
            row.move_to(&scene, offset, Some(detached));
            let now = format!("{label}:{}", row.detached());
            row.step(now);
        }
        row.button(&scene, false);
        let now = format!("release:{}", row.detached());
        row.step(now);
        finish(row, placed, &table, "attach_self_off");
    });
}

#[test]
fn a_snap_back_after_the_child_left_the_detached_box_attaches_nothing_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (mut row, placed) = build(&scene);
        row.move_to(&scene, HANDLE, None);
        row.button(&scene, true);
        row.move_to(&scene, FAR, Some(true));
        let now = format!("far:{}", row.detached());
        row.step(now);
        let _ = row.hb.remove(&row.child);
        scene.settle_for(SETTLE);
        let now = format!("removed:{}/{}", row.detached(), row.child());
        row.step(now);
        row.move_to(&scene, HANDLE, None);
        let now = format!("back:{}/{}", row.detached(), row.child());
        row.step(now);
        row.button(&scene, false);
        let now = format!("release:{}", row.detached());
        row.step(now);
        finish(row, placed, &table, "attach_without_child");
    });
}
