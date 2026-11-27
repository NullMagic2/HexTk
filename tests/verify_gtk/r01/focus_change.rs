//! Module: hex_toolkit.tests.verify_gtk.r01.focus_change
//! Purpose: Sweep send_focus_change through every lifecycle phase against GTK 3.24.
//! Created: 2026-11-25
//! Architecture: Rec logs its focus-in and focus-out class methods; for each phase a fresh Rec
//! is placed by the Scene and sent focus in, focus in again, focus out and an event of another
//! type. "result,has-focus,FOCUSED|log notify" rows are compared with probes/focus_change.out
//! from V/probes/gtk2-r01/focus_change.c (RecWidget twin).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::widget::{WidgetClass, WidgetEvent, WidgetState, WidgetStateFlags};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/focus_change.out");
const KEY_FIELDS: usize = 2;

#[derive(Default)]
struct Log(RefCell<Vec<&'static str>>);

struct Rec(Rc<Log>);

impl WidgetClass for Rec {
    fn focus_in_event(&self, _event: &WidgetEvent) -> bool {
        self.0.0.borrow_mut().push("focus_in_event");
        false
    }

    fn focus_out_event(&self, _event: &WidgetEvent) -> bool {
        self.0.0.borrow_mut().push("focus_out_event");
        false
    }
}

fn event(kind: GdkEventType, focus_in: bool) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    if kind == GdkEventType::FocusChange {
        event
            .set_payload(GdkEventPayload::Focus { in_: focus_in })
            .unwrap();
    }
    event
}

#[test]
fn send_focus_change_sets_focus_runs_the_focus_methods_and_refuses_other_events() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("send_focus_change");
        for phase in Phase::WITH_OWNER_DROP {
            let log = Rc::new(Log::default());
            let widget = WidgetState::with_class(Rc::new(Rec(log.clone())));
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let notes = Notes::watch(&widget);
            for (step, kind, focus_in) in [
                ("focus in", GdkEventType::FocusChange, true),
                ("focus in again", GdkEventType::FocusChange, true),
                ("focus out", GdkEventType::FocusChange, false),
                ("wrong type", GdkEventType::ButtonPress, false),
            ] {
                log.0.borrow_mut().clear();
                notes.take();
                let handled = widget.send_focus_change(&event(kind, focus_in), false);
                let focused = widget.get_state_flags().contains(WidgetStateFlags::FOCUSED);
                let got = format!(
                    "{},{},{}|{} {}",
                    i32::from(handled),
                    widget.has_focus(),
                    if focused { "focused" } else { "plain" },
                    log.0.borrow().join(","),
                    notes.take()
                );
                let want = table.want(&format!("{}|{step}", phase.label()));
                sweep.check(step, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
