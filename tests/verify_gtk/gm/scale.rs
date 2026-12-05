//! Module: hex_toolkit.tests.verify_gtk.gm.scale
//! Purpose: Check the ScaleClass draw_value slot against GTK 3.24: it can be overridden and
//! chained, and no drawing or public call reaches it in any phase.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/scalegm.out (V/probes/gtk-missing/scalegm.c). LogScale logs,
//! ChainScale logs and chains to LogScale, PlainScale logs and chains to the default slot, which
//! (GTK's NULL slot) does nothing: it pushes "base-null" when that call logged nothing. Each class
//! goes through the four phases; the drawn steps queue a redraw and settle.

use crate::fixture::on_scenario_stack;
use crate::gtk_gm_support::{Closer, Log};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::scale::{Scale, ScaleClass, ScalePosition};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/scalegm.out");
const KEY_FIELDS: usize = 4;
const DRAW_SETTLE: Duration = Duration::from_millis(30);
const REQUEST_WIDTH: i32 = 80;

#[derive(Clone)]
struct LogScale(Log);

impl ScaleClass for LogScale {
    fn draw_value(&self, _scale: &Scale) {
        self.0.push("draw_value");
    }
}

struct ChainScale(LogScale);

impl ScaleClass for ChainScale {
    fn draw_value(&self, scale: &Scale) {
        self.0.0.push("chain");
        self.0.draw_value(scale);
    }
}

/// The trait's own slots, as a class that overrides nothing.
struct DefaultScale;

impl ScaleClass for DefaultScale {}

struct PlainScale(Log);

impl ScaleClass for PlainScale {
    fn draw_value(&self, scale: &Scale) {
        self.0.push("plain");
        let before = self.0.peek();
        DefaultScale.draw_value(scale);
        if self.0.peek() == before {
            self.0.push("base-null");
        }
    }
}

fn class_of(name: &str, log: &Log) -> Rc<dyn ScaleClass> {
    match name {
        "log" => Rc::new(LogScale(log.clone())),
        "chain" => Rc::new(ChainScale(LogScale(log.clone()))),
        _ => Rc::new(PlainScale(log.clone())),
    }
}

#[test]
fn scale_draw_value_slot_is_overridable_and_never_called_by_drawing_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("scale draw_value slot");
        let log = Log::default();
        // GTK's GtkScale leaves the slot NULL; HexTk's default slot changes nothing.
        let plain = Scale::new(BoxOrientation::Horizontal, None).unwrap();
        let state = |scale: &Scale| {
            let offsets = scale.get_layout_offsets();
            let range = scale.range();
            (
                range.get_value(),
                scale.digits(),
                scale.draw_value(),
                offsets.x,
                offsets.y,
            )
        };
        let before = state(&plain);
        DefaultScale.draw_value(&plain);
        let got = if state(&plain) == before {
            "null"
        } else {
            "set"
        };
        let want = table.want("slot|scale|class|default slot");
        sweep.check("default slot", "class", got, want);
        for phase in Phase::ALL {
            for name in ["log", "chain", "plain"] {
                let adjustment = Adjustment::new(5.0, 0.0, 10.0, 1.0, 1.0, 0.0).unwrap();
                let scale = Scale::new(BoxOrientation::Horizontal, Some(adjustment)).unwrap();
                let class = class_of(name, &log);
                scale.set_class(Some(class.clone()));
                let _ = scale.widget().set_size_request(REQUEST_WIDTH, -1);
                log.take();
                let placed = scene.place(&OwnedWidget::new(scale.clone()), phase);
                let drawn = || {
                    if scale.widget().get_mapped() {
                        let _ = scale.widget().queue_draw();
                    }
                    scene.settle_for(DRAW_SETTLE);
                };
                let row = |step: &str, sweep: &mut Sweep| {
                    let key = format!("slot|{name}|{}|{step}", phase.label());
                    sweep.check(step, &key, log.take().as_str(), table.want(&key));
                };
                drawn();
                row("placed and drawn", &mut sweep);
                let _ = scale.range().set_value(7.5);
                drawn();
                row("set_value", &mut sweep);
                let _ = scale.set_digits(3);
                scale.set_value_position(ScalePosition::Left);
                drawn();
                row("digits and position", &mut sweep);
                let _ = scale.set_draw_value(false);
                drawn();
                let _ = scale.set_draw_value(true);
                drawn();
                row("draw_value toggled", &mut sweep);
                let _ = scale.add_mark(2.0, ScalePosition::Top, Some("two"));
                scale.set_has_origin(false);
                let _ = scale.get_layout_offsets();
                let _ = scale.get_layout();
                drawn();
                row("mark origin layout", &mut sweep);
                let _ = scale.range().set_value(-100.0);
                let _ = scale.range().set_value(1e9);
                let _ = scale.set_digits(-1);
                drawn();
                row("edge values", &mut sweep);
                class.draw_value(&scale);
                row("call slot", &mut sweep);
                drop(placed);
                scene.settle_for(DRAW_SETTLE);
                row("toplevel destroyed", &mut sweep);
            }
        }
        sweep.finish();
    });
}
