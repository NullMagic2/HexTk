//! Module: hex_toolkit.tests.verify_gtk.k01.composite
//! Purpose: Verify GtkRequisition values and the composite-child push and pop functions against
//! GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Rows "member|case" -> value are compared with probes/widget_composite.out,
//! printed by V/probes/gtk-k01/widget_composite.c. Requisition is a plain copyable value in
//! HexTk (new, copy and free are construction, Copy and drop); the composite-child stack is
//! per thread, as GTK's is per process on its one GUI thread.

use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::Requisition;

const TABLE: &str = include_str!("probes/widget_composite.out");
const KEY_FIELDS: usize = 2;
const EDGE_WIDTH: i32 = -5;
const EDGE_HEIGHT: i32 = 70_000;

fn compare(rows: Vec<(&str, String)>) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("composite and requisition");
    for (key, got) in rows {
        sweep.check(key, "value", got.as_str(), table.want(key));
    }
    sweep.finish();
}

fn pair(requisition: Requisition) -> String {
    format!("{},{}", requisition.width, requisition.height)
}

#[test]
fn requisitions_start_at_zero_copy_edge_values_exactly_and_stay_independent() {
    let mut rows = Vec::new();
    let mut original = Requisition::new();
    rows.push(("requisition_new|fresh", pair(original)));
    original.width = EDGE_WIDTH;
    original.height = EDGE_HEIGHT;
    let mut copy = original;
    rows.push(("requisition_copy|edge values", pair(copy)));
    copy.width = 3;
    rows.push(("requisition_copy|independent", pair(original)));
    // gtk_requisition_free: a Copy value has nothing to release; both stay readable until here.
    assert_eq!((original.width, copy.width), (EDGE_WIDTH, 3));
    rows.push(("requisition_free|both", "done".to_owned()));
    compare(rows);
}

#[test]
fn composite_child_pushes_nest_and_extra_pops_are_ignored() {
    let mut rows = Vec::new();
    let composite = |widget: WidgetState| widget.composite_child().to_string();
    rows.push(("composite_child|default", composite(WidgetState::new())));
    WidgetState::push_composite_child();
    let inner = WidgetState::new();
    WidgetState::push_composite_child();
    let nested = WidgetState::new();
    WidgetState::pop_composite_child();
    let still = WidgetState::new();
    WidgetState::pop_composite_child();
    let after = WidgetState::new();
    WidgetState::pop_composite_child();
    let extra = WidgetState::new();
    rows.push(("composite_child|pushed", composite(inner)));
    rows.push(("composite_child|nested", composite(nested)));
    rows.push(("composite_child|after one pop", composite(still)));
    rows.push(("composite_child|after both pops", composite(after)));
    rows.push(("composite_child|after extra pop", composite(extra)));
    compare(rows);
}
