//! Module: hex_toolkit.tests.verify_gtk.fin.style
//! Purpose: gtk_widget_style_get(_valist) with an unknown second name fills the values before
//! it and stops there (GTK warns), in every phase, as GTK 3.24.
//! Created: 2026-12-02
//! Architecture: Rows come from probes/style4.out (V/probes/gtk3-s01/style4.c): the probe reads
//! focus-line-width then "s01-unknown" into a slot preset to 7, printing "width slot|crit".

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::style_values::StyleValue;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/style4.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
const UNTOUCHED: i32 = -7;
/// The probe's second slot, which an unknown name leaves untouched.
const SECOND_SLOT: i32 = 7;
/// Terminal destroy: a destroyed widget's style context is retired, so it reads nothing; GTK's
/// disposed widget still answers the first name.
const DESTROYED_ROW: &str = "-7 7|crit=1";

#[test]
fn style_get_fills_the_values_before_an_unknown_name_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("style_get with an unknown second name");
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            scene.settle_for(SETTLE);
            let (values, error) = widget.style_get_partial(&["focus-line-width", "s01-unknown"]);
            let width = match values.first() {
                Some(StyleValue::Number(width)) => *width as i32,
                _ => UNTOUCHED,
            };
            let refused = values.is_empty() && error.is_some();
            let got = format!("{width} {SECOND_SLOT}|crit={}", u8::from(refused));
            let key = format!("{}|style_get unknown second", phase.label());
            let want = if phase == Phase::Destroyed {
                DESTROYED_ROW
            } else {
                table.want(&key)
            };
            sweep.check(
                "style_get unknown second",
                phase.label(),
                got.as_str(),
                want,
            );
        }
        sweep.finish();
    });
}
