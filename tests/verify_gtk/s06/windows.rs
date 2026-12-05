//! Module: hex_toolkit.tests.verify_gtk.s06.windows
//! Purpose: Check GtkWidget's shape_combine_region through its own window's lifecycle (stored
//! before realize, realized, unrealized, realized again, destroyed) and send_expose in every
//! phase and with a non-expose event, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: probes/native3.out (V/probes/gtk3-s01/native3.c, copied: the s01 rows whose
//! re-realized, destroyed and expose cases s01 did not build). Bounding shapes are read back from
//! the X server (the native window's shaped flag); exposes carry the toplevel's native window
//! like the probe's event and draws are counted by a draw handler. Criticals mean refused.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_s06_support::Closer;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_device::{GdkDevice, GdkDeviceWindow};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GdkEventWindow};
use hex_toolkit::gdk_window::GdkWindowRegion;
use hex_toolkit::geometry::{GdkRectangle, PixelRect};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/native3.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
const EXPOSE_SIDE: i32 = 20;
/// Terminal destroy: a destroyed widget refuses a new shape (GTK's disposed widget stores it
/// with criticals and has no window either).
const DESTROYED_SET: &str = "refused";

fn region() -> GdkWindowRegion {
    GdkWindowRegion::new([PixelRect::new(0, 0, 50, 40).unwrap()])
}

/// The probe's shapes(): "unrealized" or the bounding flag of the widget's own window.
fn shapes(scene: &Scene, widget: &WidgetState) -> String {
    let Some(window) = widget.get_window().filter(|_| widget.get_realized()) else {
        return "unrealized".to_owned();
    };
    scene.settle_for(SETTLE);
    let bounding = wait(scene, window.is_shaped()).expect("the shape query answers");
    format!("bounding={}", u8::from(bounding))
}

fn bounding_of(row: &str) -> String {
    row.split(['|', ' ']).next().unwrap_or_default().to_owned()
}

#[test]
fn a_stored_shape_follows_the_widget_window_through_realize_unrealize_and_destroy_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("widget shape lifecycle");
        let window = scene.window();
        let event_box = EventBox::new();
        let widget = event_box.widget();
        widget.set_size_request(60, 50).unwrap();
        window
            .set_child(Some(&OwnedWidget::new(event_box.clone())))
            .unwrap();
        widget.show().unwrap();
        let full = region();
        widget.shape_combine_region(Some(&full)).unwrap();
        widget.input_shape_combine_region(Some(&full)).unwrap();
        let mut row = |key: &str, got: String| {
            let want = bounding_of(table.want(&format!("shape|{key}")));
            sweep.check(key, "bounding", got, want);
        };
        row("before realize", shapes(&scene, &widget));
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| widget.get_mapped()), "the box maps");
        row("realized from stored", shapes(&scene, &widget));
        window.widget().hide().unwrap();
        let _ = wait(&scene, window.widget().unrealize());
        scene.settle_for(SETTLE);
        row("unrealized", shapes(&scene, &widget));
        window.widget().show().unwrap();
        assert!(
            scene.settle_until(|| widget.get_mapped()),
            "the box maps again"
        );
        row("realized again", shapes(&scene, &widget));
        widget.destroy();
        row("destroyed", shapes(&scene, &widget));
        let refused = widget.shape_combine_region(Some(&full)).is_err()
            && widget.input_shape_combine_region(None).is_err();
        let _ = table.want("shape|destroyed set");
        sweep.check(
            "destroyed set",
            "named",
            if refused { "refused" } else { "taken" },
            DESTROYED_SET,
        );
        window.widget().destroy();
        sweep.finish();
    });
}

/// The probe's expose(): an event of the type for the toplevel's native window, a 20x20 area.
fn event_for(scene: &Scene, holder: Option<&WidgetState>, kind: GdkEventType) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    if kind == GdkEventType::Expose {
        let rect = GdkRectangle {
            x: 0,
            y: 0,
            width: EXPOSE_SIDE,
            height: EXPOSE_SIDE,
        };
        event
            .set_payload(GdkEventPayload::Expose {
                area: rect,
                region: vec![rect],
                count: 0,
            })
            .unwrap();
    }
    let Some(native) = holder.and_then(WidgetState::get_window) else {
        return event;
    };
    let window = GdkDeviceWindow::new(
        &native.get_display(),
        u64::from(native.native_window().id()),
    )
    .unwrap();
    let seat = scene
        .runtime()
        .window_environment()
        .native_services()
        .unwrap()
        .displays
        .get_default_display()
        .and_then(|display| display.get_default_seat())
        .expect("the default seat");
    let (pointer, keyboard): (Option<GdkDevice>, Option<GdkDevice>) =
        (seat.get_pointer(), seat.get_keyboard());
    let (screen, _, _) = pointer.as_ref().unwrap().get_position().unwrap();
    let source = GdkEventWindow::new(window, screen, pointer, keyboard, 0).unwrap();
    event.set_window(Some(source)).unwrap();
    event
}

fn expose(scene: &Scene, widget: &WidgetState, event: &GdkEvent, draws: &Cell<u32>) -> String {
    draws.set(0);
    let result = wait(scene, widget.send_expose(event));
    let (value, crit) = match result {
        Ok(handled) => (u8::from(handled), 0),
        Err(_) => (1, 1),
    };
    format!("{value} draws={}|crit={crit}", draws.get())
}

#[test]
fn send_expose_draws_a_realized_drawable_widget_once_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("send_expose");
        for phase in [
            Phase::Unrealized,
            Phase::Mapped,
            Phase::Hidden,
            Phase::Destroyed,
        ] {
            let widget = WidgetState::new();
            let placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let draws = Rc::new(Cell::new(0));
            let sink = draws.clone();
            let _ = widget.connect_draw(move |_| {
                sink.set(sink.get() + 1);
                false
            });
            scene.settle_for(SETTLE);
            let holder = placed.window().map(|window| window.widget());
            let event = event_for(&scene, holder.as_ref(), GdkEventType::Expose);
            let key = format!("send_expose|{}", phase.label());
            let got = expose(&scene, &widget, &event, &draws);
            sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
            if phase == Phase::Mapped {
                let other = event_for(&scene, holder.as_ref(), GdkEventType::ButtonPress);
                let got = expose(&scene, &widget, &other, &draws);
                let key = "send_expose|not an expose";
                sweep.check(key, "mapped", got.as_str(), table.want(key));
                widget.hide().unwrap();
                scene.settle_for(SETTLE);
                let got = expose(&scene, &widget, &event, &draws);
                let key = "send_expose|hidden child";
                sweep.check(key, "mapped", got.as_str(), table.want(key));
            }
        }
        sweep.finish();
    });
}
