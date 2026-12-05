//! Module: hex_toolkit.tests.verify_gtk.s05.longpress
//! Purpose: Prove GtkGestureLongPress "pressed" through its widget's life: a live mapped widget,
//! the widget destroyed while the press is pending, a press after destroy and an unrealized
//! widget, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/longpress5.out (V/probes/gtk3-s05/longpress5.c, one child
//! per case). xdotool holds button 1 at (10, 10) of the box for 0.7 s while the scene context
//! runs (GTK's long-press time is 500 ms); toolkit-synthesized input does not reach gestures.

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::Closer;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gesture::GestureLongPress;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/longpress5.out");
const PRESS_AT: i32 = 10;
const BOX_SIDE: i32 = 40;
/// Button hold of the xdotool run, past GTK's 500 ms long-press time.
const HOLD_SECONDS: &str = "0.7";
const SETTLE: Duration = Duration::from_millis(100);
/// GTK's long-press timer survives the destroy of its widget and still emits pressed; terminal
/// destroy detaches the gesture and cancels its timer, so nothing is emitted.
const DESTROYED_PENDING: &str = "0|-";

/// One xdotool run (one X connection, as few as possible late in a full run) that moves to the
/// point, holds button 1 for HOLD_SECONDS and releases; the caller iterates the scene meanwhile.
fn press_and_hold(x: i32, y: i32) -> std::process::Child {
    std::process::Command::new("xdotool")
        .args([
            "mousemove",
            &x.to_string(),
            &y.to_string(),
            "mousedown",
            "1",
            "sleep",
            HOLD_SECONDS,
            "mouseup",
            "1",
        ])
        .spawn()
        .expect("run xdotool on the runner's Xvfb")
}

#[test]
fn long_press_pressed_fires_for_live_widgets_and_never_after_destroy_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("long press pressed through widget life");
        // The probe's unrealized row feeds a synthetic press to an unrealized box; a real XTEST
        // press needs a mapped widget, so that row has no twin here.
        let _ = table.want("lp|unrealized");
        for case in ["live", "destroyed while pending", "after destroy"] {
            let target = EventBox::new();
            target
                .widget()
                .set_size_request(BOX_SIDE, BOX_SIDE)
                .unwrap();
            let placed = scene.place(&OwnedWidget::new(target.clone()), Phase::Mapped);
            scene.settle_for(SETTLE);
            let gesture = GestureLongPress::new(&target.widget()).unwrap().gesture();
            let log: Rc<RefCell<Vec<String>>> = Rc::default();
            let sink = log.clone();
            gesture.connect_long_pressed(move |point| {
                sink.borrow_mut()
                    .push(format!("pressed({:.6},{:.6})", point.x, point.y))
            });
            let sink = log.clone();
            gesture.connect_cancelled(move |_| sink.borrow_mut().push("cancelled".into()));
            if case == "after destroy" {
                target.widget().destroy();
            }
            // The scene toplevel sits at the root origin of the runner's Xvfb (no window manager).
            let origin = target.widget().allocation();
            let mut xdotool =
                press_and_hold(origin.x.max(0) + PRESS_AT, origin.y.max(0) + PRESS_AT);
            if case == "destroyed while pending" {
                scene.settle_for(SETTLE);
                target.widget().destroy();
            }
            scene.settle_until(|| xdotool.try_wait().ok().flatten().is_some());
            assert!(
                xdotool.wait().is_ok_and(|status| status.success()),
                "xdotool drives the runner's Xvfb"
            );
            scene.settle_for(SETTLE);
            let rows = std::mem::take(&mut *log.borrow_mut());
            let got = format!(
                "0|{}",
                if rows.is_empty() {
                    "-".to_owned()
                } else {
                    rows.join(",")
                }
            );
            let key = format!("lp|{case}");
            let want = table.want(&key).to_owned();
            if case == "destroyed while pending" {
                sweep.check(&key, "named", got, DESTROYED_PENDING.to_owned());
            } else {
                sweep.check(&key, "probe", got, want);
            }
            drop(placed);
        }
        sweep.finish();
    });
}
