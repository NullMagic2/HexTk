//! Module: hex_toolkit.tests.verify_gtk.s05.gestures
//! Purpose: Prove GtkGestureSingle's "touch-only" generic property reads and writes in the
//! gesture's life states (widget alive, destroyed, dropped), against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Expected values are the touch-only part of the gtk2-r09 probe rows
//! "<kind>|<state>.write_single" (V/probes/gtk2-r09/gestlife.c), which set touch-only TRUE then
//! FALSE in each state. Here the generic property path (set_property/get_property "touch-only")
//! of every single-point gesture kind runs in the states idle, destroyed and finalized.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::gesture::{
    Gesture, GestureDrag, GestureLongPress, GestureMultiPress, GestureProperty, GestureSwipe,
};
use hex_toolkit::widget::Label;

const TABLE: &str = include_str!("../r09/probes/gestlife.out");

fn touch_only(gesture: &Gesture) -> &'static str {
    match gesture.get_property("touch-only") {
        Ok(GestureProperty::Bool(true)) => "1",
        Ok(GestureProperty::Bool(false)) => "0",
        _ => "?",
    }
}

/// The "touch_only=a>b" field of a probe write_single row.
fn wanted(row: &str) -> &str {
    row.split('|')
        .find(|field| field.starts_with("touch_only="))
        .expect("write_single rows name touch_only")
}

#[test]
fn touch_only_property_reads_and_writes_alike_while_alive_destroyed_and_dropped_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("touch-only through gesture states");
        for kind in ["drag", "multi_press", "long_press", "swipe"] {
            for state in ["idle", "destroyed", "finalized"] {
                let label = Label::new("g");
                let widget = label.widget().clone();
                let gesture = match kind {
                    "drag" => GestureDrag::new(&widget).unwrap().gesture(),
                    "multi_press" => GestureMultiPress::new(&widget).unwrap().gesture(),
                    "long_press" => GestureLongPress::new(&widget).unwrap().gesture(),
                    _ => GestureSwipe::new(&widget).unwrap().gesture(),
                };
                if state != "idle" {
                    widget.destroy();
                }
                if state == "finalized" {
                    drop((widget, label));
                }
                gesture
                    .set_property("touch-only", GestureProperty::Bool(true))
                    .unwrap();
                let first = touch_only(&gesture);
                gesture
                    .set_property("touch-only", GestureProperty::Bool(false))
                    .unwrap();
                let got = format!("touch_only={first}>{}", touch_only(&gesture));
                let key = format!("{kind}|{state}.write_single");
                sweep.check(&key, state, got, wanted(table.want(&key)).to_owned());
            }
        }
        sweep.finish();
    });
}
