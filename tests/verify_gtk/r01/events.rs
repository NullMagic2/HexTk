//! Module: hex_toolkit.tests.verify_gtk.r01.events
//! Purpose: Sweep every GtkWidget event virtual method through every lifecycle phase.
//! Created: 2026-11-25
//! Architecture: Rec overrides the generic event and each typed event method (map_event and
//! unmap_event included) and logs their names; for each phase a fresh Rec is placed by the
//! Scene, every event type is delivered with WidgetState::event and "result|log" is compared
//! with probes/event_phases.out from V/probes/gtk2-r01/event_phases.c (RecWidget twin).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::widget::{WidgetClass, WidgetEvent, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/event_phases.out");
const KEY_FIELDS: usize = 2;
/// The probe's spin_ms(50) after placing, so queued native events land before the sweep.
const SETTLE_AFTER_PLACE: Duration = Duration::from_millis(50);

#[derive(Default)]
struct Log(RefCell<Vec<String>>);

impl Log {
    fn push(&self, entry: String) -> bool {
        self.0.borrow_mut().push(entry);
        false
    }

    fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut()).join(",")
    }
}

struct Rec(Rc<Log>);

macro_rules! typed_events {
    ($($name:ident),* $(,)?) => {
        $(fn $name(&self, _event: &WidgetEvent) -> bool {
            self.0.push(stringify!($name).to_owned())
        })*
    };
}

impl WidgetClass for Rec {
    fn event(&self, event: &WidgetEvent) -> bool {
        self.0
            .push(format!("event({})", event.event.get_event_type() as i32))
    }

    typed_events!(
        button_press_event,
        button_release_event,
        motion_notify_event,
        scroll_event,
        key_press_event,
        key_release_event,
        enter_notify_event,
        leave_notify_event,
        focus_in_event,
        focus_out_event,
        configure_event,
        delete_event,
        destroy_event,
        property_notify_event,
        proximity_in_event,
        proximity_out_event,
        window_state_event,
        grab_broken_event,
        damage_event,
        touch_event,
        visibility_notify_event,
        selection_clear_event,
        selection_request_event,
        selection_notify_event,
        map_event,
        unmap_event,
    );
}

/// The probe's KINDS: the event type and whether a focus change is a focus-out.
const KINDS: [(GdkEventType, bool); 26] = [
    (GdkEventType::ButtonPress, false),
    (GdkEventType::ButtonRelease, false),
    (GdkEventType::MotionNotify, false),
    (GdkEventType::Scroll, false),
    (GdkEventType::KeyPress, false),
    (GdkEventType::KeyRelease, false),
    (GdkEventType::EnterNotify, false),
    (GdkEventType::LeaveNotify, false),
    (GdkEventType::FocusChange, false),
    (GdkEventType::FocusChange, true),
    (GdkEventType::Configure, false),
    (GdkEventType::Delete, false),
    (GdkEventType::Destroy, false),
    (GdkEventType::PropertyNotify, false),
    (GdkEventType::ProximityIn, false),
    (GdkEventType::ProximityOut, false),
    (GdkEventType::WindowState, false),
    (GdkEventType::GrabBroken, false),
    (GdkEventType::Damage, false),
    (GdkEventType::TouchBegin, false),
    (GdkEventType::VisibilityNotify, false),
    (GdkEventType::SelectionClear, false),
    (GdkEventType::SelectionRequest, false),
    (GdkEventType::SelectionNotify, false),
    (GdkEventType::Map, false),
    (GdkEventType::Unmap, false),
];

fn event_of(kind: GdkEventType, focus_out: bool) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    if kind == GdkEventType::FocusChange {
        event
            .set_payload(GdkEventPayload::Focus { in_: !focus_out })
            .unwrap();
    }
    event
}

/// Delivers the kinds selected by the filter in every phase (plus owner-dropped).
fn sweep_events(title: &str, selected: fn(GdkEventType) -> bool) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::WITH_OWNER_DROP {
            let log = Rc::new(Log::default());
            let widget = WidgetState::with_class(Rc::new(Rec(log.clone())));
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            scene.settle_for(SETTLE_AFTER_PLACE);
            for (kind, focus_out) in KINDS {
                if !selected(kind) {
                    continue;
                }
                log.take();
                let handled = widget.event(&event_of(kind, focus_out));
                let got = format!("{}|{}", i32::from(handled), log.take());
                let suffix = if focus_out { " out" } else { "" };
                let key = format!("{}|{}{suffix}", phase.label(), kind as i32);
                let want = table.want(&key);
                sweep.check(
                    &format!("{kind:?}{suffix}"),
                    phase.label(),
                    got.as_str(),
                    want,
                );
            }
        }
        sweep.finish();
    });
}

#[test]
fn pointer_event_methods_run_only_on_a_realized_widget_and_never_after_destroy() {
    sweep_events("pointer event methods", |kind| {
        use GdkEventType as T;
        matches!(
            kind,
            T::ButtonPress
                | T::ButtonRelease
                | T::MotionNotify
                | T::Scroll
                | T::EnterNotify
                | T::LeaveNotify
                | T::TouchBegin
                | T::ProximityIn
                | T::ProximityOut
                | T::GrabBroken
        )
    });
}

#[test]
fn key_and_focus_event_methods_follow_the_realized_guard_and_its_focus_exception() {
    sweep_events("key and focus event methods", |kind| {
        use GdkEventType as T;
        matches!(kind, T::KeyPress | T::KeyRelease | T::FocusChange)
    });
}

#[test]
fn window_and_selection_event_methods_run_only_on_a_realized_widget() {
    sweep_events("window and selection event methods", |kind| {
        use GdkEventType as T;
        matches!(
            kind,
            T::Configure
                | T::Delete
                | T::Destroy
                | T::PropertyNotify
                | T::WindowState
                | T::Damage
                | T::VisibilityNotify
                | T::SelectionClear
                | T::SelectionRequest
                | T::SelectionNotify
                | T::Map
                | T::Unmap
        )
    });
}
