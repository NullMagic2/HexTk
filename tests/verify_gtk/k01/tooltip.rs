//! Module: hex_toolkit.tests.verify_gtk.k01.tooltip
//! Purpose: Sweep the GtkWidget custom tooltip window and tooltip query members through every
//! lifecycle phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A fresh base widget is placed by the Scene in each phase; after each call the
//! row records the tooltip window, has-tooltip and tooltip text, as the probe's state() prints
//! them. Rows are compared with probes/widget_tooltip.out printed by
//! V/probes/gtk-k01/widget_tooltip.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/widget_tooltip.out");
const KEY_FIELDS: usize = 2;
/// A destroyed widget refuses every tooltip write in HexTk (GTK applies them), so each row
/// keeps the initial state.
const DESTROYED_ROW: &str = "null,false,null";

fn state(widget: &WidgetState) -> String {
    let window = if widget.get_tooltip_window().is_some() {
        "object"
    } else {
        "null"
    };
    let text = if widget.get_tooltip_text().is_some() {
        "set"
    } else {
        "null"
    };
    format!("{window},{},{text}", widget.get_has_tooltip())
}

#[test]
fn custom_tooltip_windows_and_tooltip_queries_follow_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("tooltip members");
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let tip = scene.window();
            let mut rows = vec![("initial", state(&widget))];
            let _ = widget.set_tooltip_window(Some(&tip));
            rows.push(("set_tooltip_window", state(&widget)));
            let _ = widget.set_tooltip_text(Some("tip"));
            rows.push(("set_tooltip_text with window", state(&widget)));
            let _ = widget.set_tooltip_window(None);
            rows.push(("set_tooltip_window null", state(&widget)));
            let _ = widget.set_has_tooltip(false);
            rows.push(("set_has_tooltip false", state(&widget)));
            let _ = widget.trigger_tooltip_query();
            rows.push(("trigger_tooltip_query", state(&widget)));
            let _ = widget.set_tooltip_text(None);
            rows.push(("set_tooltip_text null", state(&widget)));
            tip.widget().destroy();
            for (member, got) in rows {
                let want = if phase == Phase::Destroyed {
                    DESTROYED_ROW
                } else {
                    table.want(&format!("{}|{member}", phase.label()))
                };
                sweep.check(member, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
