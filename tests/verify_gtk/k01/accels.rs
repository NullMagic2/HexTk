//! Module: hex_toolkit.tests.verify_gtk.k01.accels
//! Purpose: Sweep GtkWidget accelerators (add, remove, list, can-activate and the
//! accel-closures-changed signal) through every lifecycle phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A Button ("clicked" is its action signal) is placed by the Scene in each phase
//! and a fresh group joins its toplevel when there is one; each step records its result, the
//! number of accel closures and the accel-closures-changed count. Rows are compared with
//! probes/widget_accels.out printed by V/probes/gtk-k01/widget_accels.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{
    ACCEL_CONTROL, AcceleratorFlags, AcceleratorGroup, AcceleratorKey, AcceleratorPolicy,
};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/widget_accels.out");
const KEY_FIELDS: usize = 2;
const SIGNAL: &str = "clicked";
const KEY_A: u32 = 0x61;
/// A destroyed widget refuses accelerator changes, handler connections and the can-activate
/// query in HexTk (GTK accepts them), so its rows keep the initial counts and read "error".
const DESTROYED_ROWS: [(&str, &str); 7] = [
    ("initial", "-,0,0"),
    ("add_accelerator", "-,0,0"),
    ("add_accelerator again", "-,0,0"),
    ("can_activate_accel", "error,0,0"),
    ("remove_accelerator", "error,0,0"),
    ("remove_accelerator again", "error,0,0"),
    ("remove_accelerator absent", "error,0,0"),
];

#[test]
fn accelerators_add_remove_list_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("accelerators");
        let key = AcceleratorKey {
            keyval: KEY_A,
            modifiers: ACCEL_CONTROL,
        };
        for phase in Phase::ALL {
            let button = Button::new("b");
            let widget = button.widget().clone();
            let placed = scene.place(&OwnedWidget::new(button.clone()), phase);
            let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
            if let Some(window) = placed.window() {
                window.add_accel_group(&group).unwrap();
            }
            let changed = Rc::new(Cell::new(0));
            let sink = changed.clone();
            let _ = widget.connect_accel_closures_changed(move |_| sink.set(sink.get() + 1));
            let row = |result: &str| {
                let closures = widget.list_accel_closures().len();
                format!("{result},{closures},{}", changed.get())
            };
            let mut rows = vec![("initial", row("-"))];
            let visible = AcceleratorFlags::VISIBLE;
            let _ = widget.add_accelerator(SIGNAL, &group, key, visible);
            rows.push(("add_accelerator", row("-")));
            let _ = widget.add_accelerator(SIGNAL, &group, key, visible);
            rows.push(("add_accelerator again", row("-")));
            let can = widget
                .can_activate_accel(SIGNAL)
                .map_or("error".to_owned(), |can| can.to_string());
            rows.push(("can_activate_accel", row(&can)));
            for step in [
                "remove_accelerator",
                "remove_accelerator again",
                "remove_accelerator absent",
            ] {
                let removed = widget
                    .remove_accelerator(&group, key)
                    .map_or("error".to_owned(), |removed| removed.to_string());
                rows.push((step, row(&removed)));
            }
            for (step, got) in rows {
                let want = match DESTROYED_ROWS.iter().find(|(name, _)| *name == step) {
                    Some((_, row)) if phase == Phase::Destroyed => *row,
                    _ => table.want(&format!("{}|{step}", phase.label())),
                };
                sweep.check(step, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
