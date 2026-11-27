//! Module: hex_toolkit.tests.verify_gtk.r02.functions_more
//! Purpose: Verify gtk_grab_get_current and gtk_device_grab_add with boundary widgets (none, a
//! mapped widget, a destroyed holder, an unparented widget, a repeated add) and
//! gtk_get_event_widget, gtk_propagate_event and gtk_main_do_event with events of live,
//! unrealized and destroyed widgets, against GTK 3.24.
//! Created: 2026-11-26
//! Architecture: A scene toplevel holds an event box with a button-press handler; events are
//! button presses built on the event box's window (probes/functions_more.out from
//! V/probes/gtk2-r02/functions_more.c, one probe process per case). GTK's process-wide default
//! group and event loop are the scene environment's group and EventRuntime.

use crate::fixture::on_scenario_stack;
use crate::gtk_r02_support::{tag, tagged};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_device::{GdkDevice, GdkDeviceWindow};
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload, GdkEventType, GdkEventWindow, GdkPointerEvent,
};
use hex_toolkit::widget::{Label, WidgetEventKind, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::window_group::{device_grab_add, device_grab_remove, grab_get_current};
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/functions_more.out");
const KEY_FIELDS: usize = 2;
/// Open row (ignored test): GTK puts a device grab of a widget outside any toplevel into the
/// default window group; HexTk refuses it with NotMember (window_group.rs, the other job's file).
const OPEN_ROWS: [&str; 1] = ["device_grab_add unparented"];

struct Stage {
    window: Window,
    target: EventBox,
    target_tag: String,
    presses: Rc<Cell<u32>>,
}

fn stage(scene: &Scene) -> Stage {
    let window = scene.window();
    let target = EventBox::new();
    let target_tag = tag(&target.widget());
    let presses = Rc::new(Cell::new(0));
    let sink = presses.clone();
    target
        .widget()
        .connect_specific_event(WidgetEventKind::ButtonPress, move |_| {
            sink.set(sink.get() + 1);
            false
        })
        .unwrap();
    window
        .set_child(Some(&OwnedWidget::new(target.clone())))
        .unwrap();
    target.widget().show().unwrap();
    window.widget().show().unwrap();
    assert!(scene.settle_until(|| target.widget().get_mapped()));
    scene.settle_for(std::time::Duration::from_millis(20));
    Stage {
        window,
        target,
        target_tag,
        presses,
    }
}

fn pointer(scene: &Scene) -> GdkDevice {
    let services = scene
        .runtime()
        .window_environment()
        .native_services()
        .unwrap();
    services
        .displays
        .get_default_display()
        .and_then(|display| display.get_default_seat())
        .and_then(|seat| seat.get_pointer())
        .expect("the master pointer")
}

fn press_on(scene: &Scene, widget: &WidgetState) -> GdkEvent {
    let native = widget.get_window().expect("a realized widget");
    let window = GdkDeviceWindow::new(
        &native.get_display(),
        u64::from(native.native_window().id()),
    )
    .unwrap();
    let device = pointer(scene);
    let (screen, _, _) = device.get_position().unwrap();
    let mut event = GdkEvent::new(GdkEventType::ButtonPress);
    event
        .set_payload(GdkEventPayload::Button {
            pointer: GdkPointerEvent::default(),
            button: 1,
        })
        .unwrap();
    let source = GdkEventWindow::new(window, screen, Some(device), None, 0).unwrap();
    event.set_window(Some(source)).unwrap();
    event
}

fn who(widget: Option<WidgetState>, target: &str) -> &'static str {
    match widget {
        None => "null",
        Some(w) if tagged(&w, target) => "button",
        Some(_) => "other",
    }
}

fn compare(sweep: &mut Sweep, table: &ProbeTable, case: &str, rows: Vec<(&str, String)>) {
    for (step, got) in rows {
        sweep.check(
            step,
            case,
            got.as_str(),
            table.want(&format!("{case}|{step}")),
        );
    }
}

#[test]
fn grab_get_current_follows_the_grab_and_drops_a_destroyed_holder_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = scene.runtime().window_environment();
        let stage = stage(&scene);
        let current = || grab_get_current(&environment).map(|g| g.widget_state());
        let mut rows = vec![(
            "grab_get_current none",
            who(current(), &stage.target_tag).to_owned(),
        )];
        let _ = stage.target.widget().grab_add();
        rows.push((
            "grab_get_current button",
            who(current(), &stage.target_tag).to_owned(),
        ));
        stage.target.widget().destroy();
        rows.push((
            "grab_get_current destroyed",
            who(current(), &stage.target_tag).to_owned(),
        ));
        let mut sweep = Sweep::new("grab_get_current");
        compare(&mut sweep, &table, "grabs", rows);
        stage.window.widget().destroy();
        sweep.finish();
    });
}

fn device_grab_rows(scene: &Scene, open: bool) -> Vec<(&'static str, String)> {
    let environment = scene.runtime().window_environment();
    let stage = stage(scene);
    let device = pointer(scene);
    let group = environment.default_group();
    let current = |tag: &str| {
        who(
            group
                .get_current_device_grab(&device)
                .map(|g| g.widget_state()),
            tag,
        )
    };
    let mut rows = Vec::new();
    if open {
        let loose = Label::new("l");
        let loose_tag = tag(loose.widget());
        let _ = device_grab_add(&OwnedWidget::new(loose.clone()), &device, true);
        rows.push(("device_grab_add unparented", current(&loose_tag).to_owned()));
        let _ = device_grab_remove(loose.widget(), &device);
        return rows;
    }
    let owned = OwnedWidget::new(stage.target.clone());
    let _ = device_grab_add(&owned, &device, true);
    rows.push((
        "device_grab_add button",
        current(&stage.target_tag).to_owned(),
    ));
    let _ = device_grab_add(&owned, &device, false);
    rows.push((
        "device_grab_add twice",
        current(&stage.target_tag).to_owned(),
    ));
    let _ = device_grab_remove(&stage.target.widget(), &device);
    rows.push(("device_grab_remove", current(&stage.target_tag).to_owned()));
    stage.window.widget().destroy();
    rows
}

#[test]
fn device_grab_add_takes_a_mapped_widget_once_and_releases_it_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("device grabs");
        compare(
            &mut sweep,
            &table,
            "device grab",
            device_grab_rows(&scene, false),
        );
        sweep.finish();
    });
}

#[test]
#[ignore = "open: GTK grabs a device for a widget outside any toplevel in the default window group; HexTk's device_grab_add refuses it with NotMember (window_group.rs, the other job's file)"]
fn device_grab_add_puts_an_unparented_widget_in_the_default_group_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("unparented device grab");
        let rows = device_grab_rows(&scene, true);
        assert!(rows.iter().all(|(step, _)| OPEN_ROWS.contains(step)));
        compare(&mut sweep, &table, "device grab", rows);
        sweep.finish();
    });
}

#[test]
fn event_widget_propagation_and_main_dispatch_need_a_live_realized_widget_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let runtime = scene.runtime().event_runtime().expect("scene services");
        let stage = stage(&scene);
        let event = press_on(&scene, &stage.target.widget());
        let mut rows = vec![(
            "get_event_widget live",
            who(runtime.get_event_widget(&event), &stage.target_tag).to_owned(),
        )];
        let _ = runtime.propagate_event(&stage.target.widget(), &event);
        let presses = stage.presses.get();
        rows.push((
            "propagate_event live",
            format!("{} {presses}", i32::from(presses > 0)),
        ));
        stage.presses.set(0);
        let _ = runtime.main_do_event(&event);
        rows.push(("main_do_event live", stage.presses.get().to_string()));
        stage.presses.set(0);
        let loose = EventBox::new();
        let loose_presses = Rc::new(Cell::new(0));
        let sink = loose_presses.clone();
        loose
            .widget()
            .connect_specific_event(WidgetEventKind::ButtonPress, move |_| {
                sink.set(sink.get() + 1);
                false
            })
            .unwrap();
        let _ = runtime.propagate_event(&loose.widget(), &event);
        let presses = loose_presses.get();
        rows.push((
            "propagate_event unrealized",
            format!("{} {presses}", i32::from(presses > 0)),
        ));
        let windowless = GdkEvent::new(GdkEventType::ButtonPress);
        rows.push((
            "get_event_widget windowless",
            who(runtime.get_event_widget(&windowless), &stage.target_tag).to_owned(),
        ));
        stage.target.widget().destroy();
        rows.push((
            "get_event_widget destroyed",
            who(runtime.get_event_widget(&event), &stage.target_tag).to_owned(),
        ));
        let _ = runtime.main_do_event(&event);
        rows.push(("main_do_event destroyed", stage.presses.get().to_string()));
        let mut sweep = Sweep::new("event functions");
        compare(&mut sweep, &table, "events", rows);
        stage.window.widget().destroy();
        sweep.finish();
    });
}
