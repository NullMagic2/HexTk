//! Module: hex_toolkit.tests.verify_gtk.k09.timed
//! Purpose: Prove mapped GtkRevealer and GtkStack transitions (immediate at duration 0, running
//! then finished at duration 100) and the GtkFrame compute_child_allocation class hook against
//! GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/timed.out (V/probes/gtk-k09/timed.c). Each transition is
//! sampled right after the call and again once it finished (a bounded settle), with the
//! notify names in between. The frame subclass returns a fixed child rectangle.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, watch};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::frame::{Frame, FrameClass, FrameShadowType};
use hex_toolkit::frame_layout::{FrameComputedChild, FrameMeasureError, FrameRectangle};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::revealer::Revealer;
use hex_toolkit::stack::{Stack, StackTransitionType};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/timed.out");
const REVEALER_PROPS: [&str; 2] = ["reveal-child", "child-revealed"];
const STACK_PROPS: [&str; 2] = ["transition-running", "visible-child"];
const SETTLE: Duration = Duration::from_millis(150);

#[test]
fn mapped_revealer_and_stack_transitions_run_and_finish_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("mapped transitions");
        for duration in [0, 100] {
            let log = Log::default();
            let r = Revealer::new();
            r.set_child(Some(kid("k", &log))).unwrap();
            r.set_transition_duration(duration).unwrap();
            let owned = OwnedWidget::new(r.clone());
            let _placed = scene.place(&owned, Phase::Mapped);
            watch(&r.widget(), &REVEALER_PROPS, &log);
            log.take();
            let _ = r.set_reveal_child(true);
            let key = format!("revealer reveal duration {duration}");
            let now = format!("{}|{}", b01(r.child_revealed()), log.take());
            sweep.check(
                &key,
                "now",
                now.as_str(),
                table.want(&format!("timed|{key} now")),
            );
            scene.settle_until(|| r.child_revealed());
            let done = format!("{}|{}", b01(r.child_revealed()), log.take());
            sweep.check(
                &key,
                "done",
                done.as_str(),
                table.want(&format!("timed|{key} done")),
            );
        }
        for duration in [0, 100] {
            let log = Log::default();
            let s = Stack::new();
            s.add_named(kid("a", &log), "a".to_owned()).unwrap();
            s.add_named(kid("b", &log), "b".to_owned()).unwrap();
            s.set_transition_type(StackTransitionType::Crossfade)
                .unwrap();
            s.set_transition_duration(duration).unwrap();
            let owned = OwnedWidget::new(s.clone());
            let _placed = scene.place(&owned, Phase::Mapped);
            watch(&s.widget(), &STACK_PROPS, &log);
            log.take();
            let _ = s.set_visible_child_name("b");
            let key = format!("stack crossfade duration {duration}");
            let now = format!("{}|{}", b01(s.transition_running()), log.take());
            sweep.check(
                &key,
                "now",
                now.as_str(),
                table.want(&format!("timed|{key} now")),
            );
            scene.settle_until(|| !s.transition_running());
            let done = format!("{}|{}", b01(s.transition_running()), log.take());
            sweep.check(
                &key,
                "done",
                done.as_str(),
                table.want(&format!("timed|{key} done")),
            );
        }
        sweep.finish();
    });
}

/// A frame class that places the child at 3,4 with size 20x10, as the probe's subclass.
struct FixedChild(Log);

impl FrameClass for FixedChild {
    fn compute_child_allocation(
        &self,
        _frame: &Frame,
        _bounds: PixelRect,
        parent: &mut dyn FnMut() -> Result<FrameComputedChild, FrameMeasureError>,
    ) -> Result<FrameComputedChild, FrameMeasureError> {
        self.0.push("class:compute-child-allocation");
        let mut computed = parent()?;
        computed.rectangle = FrameRectangle {
            x: 3,
            y: 4,
            width: 20,
            height: 10,
        };
        Ok(computed)
    }
}

#[test]
fn a_frame_compute_child_allocation_override_places_the_child_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let log = Log::default();
        let frame = Frame::new(None).unwrap();
        frame.set_shadow_type(FrameShadowType::None).unwrap();
        frame
            .set_frame_class(Some(Rc::new(FixedChild(log.clone()))))
            .unwrap();
        let k = kid("k", &log);
        frame.set_content(Some(k.clone())).unwrap();
        log.take();
        let owned = OwnedWidget::new(frame.clone());
        let _placed = scene.place(&owned, Phase::Mapped);
        scene.settle_for(SETTLE);
        let a = k.widget_state().allocation();
        let called = if log.take().contains("class:compute") {
            "called"
        } else {
            "idle"
        };
        let got = format!("{},{},{},{} {called}", a.x, a.y, a.width, a.height);
        assert_eq!(got, table.want("frame|compute_child_allocation"));
    });
}
