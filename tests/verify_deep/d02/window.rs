//! Module: hex_toolkit.tests.verify_deep.d02.window
//! Purpose: Verify GtkWindow 3.24 lifecycle under Xvfb: close and delete-event, hide_on_delete,
//! destroy-with-parent and transient-for, modal, maximize and fullscreen with window-state-event
//! and notify::is-maximized, default size against resize, move and get_position, decorated and
//! set_titlebar before and after realize, and present.
//! Created: 2026-11-17
//! Architecture: The d02 Stage opens the display through gtk_init; every wait is a bounded
//! settle of the runtime context. Xvfb runs no window manager, so state requests are made while
//! the window is realized but unmapped, where GDK edits _NET_WM_STATE itself and the property
//! change comes back as a synthesized window-state-event.

use crate::deep_d02_harness::{QUIET_PERIOD, Stage, button, entries, event_box, only, trace};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::gdk_event::GdkEventPayload;
use hex_toolkit::gdk_window::{GDK_WINDOW_STATE_FULLSCREEN, GDK_WINDOW_STATE_MAXIMIZED};
use hex_toolkit::widget::{WidgetEventKind, WidgetLifecycleKind};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::Cell;
use std::rc::Rc;

const DEFAULT_SIZE: (i32, i32) = (320, 240);
const RESIZED: (f64, f64) = (280.0, 190.0);
const MOVED_TO: (f64, f64) = (73.0, 41.0);

fn shown(stage: &Stage, window: &Window) {
    window.widget().show().unwrap();
    assert!(
        stage.settle_until(|| window.widget().get_mapped()),
        "toplevel maps"
    );
}

/// Records each window-state-event that changes the flag as "set" or "unset".
fn trace_window_state(window: &Window, flag: u32, log: &NameLog) {
    let sink = log.clone();
    window
        .widget()
        .connect_specific_event(WidgetEventKind::WindowState, move |event| {
            if let GdkEventPayload::WindowState {
                changed_mask,
                new_window_state,
            } = event.event.payload()
            {
                if changed_mask & flag != 0 {
                    let set = new_window_state & flag != 0;
                    sink.push(if set { "set" } else { "unset" });
                }
            }
            false
        })
        .unwrap();
}

#[test]
fn close_of_an_unrealized_window_does_nothing() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        assert!(window.close(&stage.events()).unwrap().is_none());
        stage.settle_for(QUIET_PERIOD);
        assert!(!window.widget().is_destroyed());
        window.widget().destroy();
    });
}

#[test]
fn close_delivers_delete_event_and_an_unhandled_one_destroys_the_window() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let log = NameLog::default();
        trace(&window.widget(), "window", &log);
        let sink = log.clone();
        window
            .widget()
            .connect_specific_event(WidgetEventKind::Delete, move |event| {
                sink.push(&format!("window:delete-event:{}", event.event.send_event()));
                false
            })
            .unwrap();
        shown(&stage, &window);
        let native = window.widget().get_window().expect("native window");
        log.clear();
        assert!(window.close(&stage.events()).unwrap().is_some());
        assert!(
            !window.widget().is_destroyed(),
            "gtk_window_close delivers from an idle, not at once"
        );
        assert!(stage.settle_until(|| window.widget().is_destroyed()));
        let names = only(&log, &["delete-event:true", "destroy"]);
        assert_eq!(
            names,
            entries(&["window:delete-event:true", "window:destroy"])
        );
        assert!(stage.settle_until(|| native.is_destroyed()));
    });
}

#[test]
fn delete_event_handled_by_hide_on_delete_keeps_the_window() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let deletes = Rc::new(Cell::new(0));
        let counter = deletes.clone();
        window
            .widget()
            .connect_specific_event(WidgetEventKind::Delete, move |event| {
                counter.set(counter.get() + 1);
                event.widget.hide_on_delete().unwrap()
            })
            .unwrap();
        shown(&stage, &window);
        window.close(&stage.events()).unwrap();
        assert!(stage.settle_until(|| deletes.get() == 1));
        assert!(stage.settle_until(|| !window.widget().get_mapped()));
        assert!(!window.widget().is_destroyed() && !window.widget().is_visible());
        assert!(
            window.widget().get_realized(),
            "hiding keeps the native window"
        );
        shown(&stage, &window);
        window.widget().destroy();
    });
}

#[test]
fn destroy_with_parent_follows_the_transient_parent() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let parent = stage.window("parent");
        let (follower, survivor) = (stage.window("follower"), stage.window("survivor"));
        let transient = NameLog::watch_widget(&survivor.widget());
        for window in [&follower, &survivor] {
            window.set_transient_for(Some(&parent)).unwrap();
        }
        assert_eq!(transient.count("transient-for"), 1);
        let flags = NameLog::watch_widget(&follower.widget());
        follower.set_destroy_with_parent(true);
        follower.set_destroy_with_parent(true);
        assert!(follower.destroy_with_parent() && !survivor.destroy_with_parent());
        assert_eq!(flags.count("destroy-with-parent"), 1);
        assert!(
            follower
                .transient_for()
                .is_some_and(|window| &*window.widget().get_name() == "parent")
        );
        shown(&stage, &parent);
        shown(&stage, &follower);
        parent.widget().destroy();
        assert!(
            follower.widget().is_destroyed(),
            "destroyed with its parent"
        );
        assert!(!survivor.widget().is_destroyed());
        assert!(
            survivor.transient_for().is_none(),
            "the dead parent is unset"
        );
        assert!(
            follower.set_transient_for(Some(&survivor)).is_err()
                || follower.widget().is_destroyed()
        );
        assert!(
            survivor.set_transient_for(Some(&survivor)).is_err(),
            "a window cannot be its own transient parent"
        );
        survivor.widget().destroy();
    });
}

#[test]
fn modal_notifies_once_and_reads_back() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        window.widget().realize().unwrap();
        let native = window
            .native_adapter()
            .expect("realized window has an adapter");
        let log = NameLog::watch_widget(&window.widget());
        assert!(!window.get_modal());
        window.set_modal(true).unwrap();
        window.set_modal(true).unwrap();
        assert!(window.get_modal());
        assert_eq!(log.count("modal"), 1);
        assert!(
            stage.settle_until(|| stage.wait(native.get_modal()).unwrap()),
            "the native modal hint follows"
        );
        window.set_modal(false).unwrap();
        assert_eq!(log.count("modal"), 2);
        assert!(!window.get_modal());
        window.widget().destroy();
    });
}

#[test]
fn maximize_before_map_synthesizes_window_state_and_is_maximized() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        window.widget().realize().unwrap();
        let native = window.native_adapter().expect("adapter");
        let (states, notes) = (NameLog::default(), NameLog::watch_widget(&window.widget()));
        trace_window_state(&window, GDK_WINDOW_STATE_MAXIMIZED, &states);
        assert!(!window.is_maximized());
        stage.wait(native.maximize()).unwrap();
        assert!(
            stage.settle_until(|| states.count("set") == 1),
            "window-state-event: {:?}",
            states.names()
        );
        assert!(window.is_maximized());
        assert_eq!(notes.count("is-maximized"), 1);
        stage.wait(native.unmaximize()).unwrap();
        assert!(stage.settle_until(|| states.count("unset") == 1));
        assert!(!window.is_maximized());
        assert_eq!(notes.count("is-maximized"), 2);
        window.widget().destroy();
    });
}

#[test]
fn fullscreen_before_map_synthesizes_window_state() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        window.widget().realize().unwrap();
        let native = window.native_adapter().expect("adapter");
        let states = NameLog::default();
        trace_window_state(&window, GDK_WINDOW_STATE_FULLSCREEN, &states);
        stage.wait(native.fullscreen()).unwrap();
        assert!(stage.settle_until(|| states.count("set") == 1));
        assert!(window.is_fullscreen() && !window.is_maximized());
        stage.wait(native.unfullscreen()).unwrap();
        assert!(stage.settle_until(|| states.count("unset") == 1));
        assert!(!window.is_fullscreen());
        window.widget().destroy();
    });
}

#[test]
fn default_size_applies_on_first_map_and_resize_changes_it_later() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let log = NameLog::watch_widget(&window.widget());
        let (width, height) = DEFAULT_SIZE;
        window.set_default_size(width, height).unwrap();
        window.set_default_size(width, height).unwrap();
        assert_eq!(log.count("default-width"), 1);
        assert_eq!(log.count("default-height"), 1);
        assert!(
            window.set_default_size(-2, height).is_err(),
            "below -1 is refused"
        );
        shown(&stage, &window);
        let native = window.native_adapter().expect("adapter");
        let expected = (f64::from(width), f64::from(height));
        assert!(stage.settle_until(|| stage.wait(native.get_size()).unwrap() == expected));
        stage.wait(native.resize(RESIZED.0, RESIZED.1)).unwrap();
        assert!(stage.settle_until(|| stage.wait(native.get_size()).unwrap() == RESIZED));
        let default = window.default_size();
        assert_eq!(
            (default.width, default.height),
            DEFAULT_SIZE,
            "resize keeps the default"
        );
        window.widget().destroy();
    });
}

#[test]
fn move_is_reported_by_get_position_without_a_window_manager() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        shown(&stage, &window);
        let native = window.native_adapter().expect("adapter");
        stage
            .wait(native.move_window(MOVED_TO.0, MOVED_TO.1))
            .unwrap();
        assert!(
            stage.settle_until(|| stage.wait(native.get_position()).unwrap() == MOVED_TO),
            "position {:?}",
            stage.wait(native.get_position())
        );
        window.widget().hide().unwrap();
        assert!(stage.settle_until(|| !window.widget().get_mapped()));
        window.widget().destroy();
        assert!(
            stage.wait(native.get_position()).is_err(),
            "a destroyed window has no position"
        );
    });
}

#[test]
fn decorated_notifies_once_before_and_after_realize() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let log = NameLog::watch_widget(&window.widget());
        assert!(window.get_decorated());
        window.request_decorated(false).unwrap();
        window.request_decorated(false).unwrap();
        assert!(!window.get_decorated());
        assert_eq!(log.count("decorated"), 1);
        shown(&stage, &window);
        let native = window.native_adapter().expect("adapter");
        assert!(!stage.wait(native.get_decorated()).unwrap());
        stage.wait(native.set_decorated(true)).unwrap();
        assert!(window.get_decorated() && stage.wait(native.get_decorated()).unwrap());
        assert_eq!(log.count("decorated"), 2);
        window.widget().destroy();
    });
}

#[test]
fn titlebar_set_before_realize_is_parented_and_maps_with_the_window() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let titlebar = button("titlebar");
        titlebar.widget().show().unwrap();
        let log = NameLog::default();
        trace(titlebar.widget(), "titlebar", &log);
        window
            .set_titlebar(Some(&OwnedWidget::new(titlebar.clone())))
            .unwrap();
        assert_eq!(
            only(&log, &["parent-set", "hierarchy-changed"]),
            entries(&["titlebar:parent-set", "titlebar:hierarchy-changed"])
        );
        assert!(window.titlebar().is_some());
        let mut each = 0;
        OwnedWidget::new(window.clone())
            .foreach(|_| each += 1)
            .unwrap();
        assert_eq!(
            each, 1,
            "gtk_window_forall visits the custom titlebar even without internals (hex2-h06 probe)"
        );
        shown(&stage, &window);
        assert!(stage.settle_until(|| log.count("titlebar:map") == 1));
        assert_eq!(
            only(&log, &["realize", "map"]),
            entries(&["titlebar:realize", "titlebar:map"])
        );
        log.clear();
        window.set_titlebar(None).unwrap();
        assert_eq!(
            only(&log, &["unmap", "unrealize", "parent-set"]),
            entries(&[
                "titlebar:unmap",
                "titlebar:unrealize",
                "titlebar:parent-set"
            ])
        );
        window.widget().destroy();
        assert!(
            !titlebar.widget().is_destroyed(),
            "a removed titlebar survives"
        );
        titlebar.widget().destroy();
    });
}

#[test]
fn present_shows_maps_and_activates_the_window() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        window.widget().realize().unwrap();
        let native = window.native_adapter().expect("adapter");
        let log = NameLog::default();
        trace(&window.widget(), "window", &log);
        let sink = log.clone();
        window
            .widget()
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Show {
                    sink.push("shown");
                }
            })
            .unwrap();
        stage.wait(native.present()).unwrap();
        assert!(window.widget().is_visible() && window.widget().get_mapped());
        // gtk_window_present of a hidden window only shows it; presenting the shown window
        // activates it (V/probes/gtk-k06/show_focus.c).
        stage.wait(native.present()).unwrap();
        assert!(
            stage.settle_until(|| window.is_active()),
            "present activates"
        );
        assert_eq!(log.count("window:show"), 1);
        stage.wait(native.present()).unwrap();
        assert_eq!(
            log.count("window:show"),
            1,
            "presenting a shown window does not show again"
        );
        window.widget().destroy();
    });
}

#[test]
fn realize_sets_the_window_property_and_unrealize_clears_it() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let holder = event_box("holder");
        window
            .set_child(Some(&OwnedWidget::new(holder.clone())))
            .unwrap();
        let log = NameLog::watch_widget(&window.widget());
        let inner = NameLog::watch_widget(&holder.widget());
        assert!(window.widget().get_window().is_none());
        window.widget().realize().unwrap();
        let native = window
            .widget()
            .get_window()
            .expect("realized toplevel window");
        assert_eq!(log.count("window"), 1);
        assert!(window.widget().get_has_window());
        holder.widget().realize().unwrap();
        let own = holder.widget().get_window().expect("event box window");
        assert_eq!(inner.count("window"), 1);
        let parent = holder.widget().get_parent_window().unwrap().unwrap();
        assert_eq!(parent.native_window().id(), native.native_window().id());
        assert_ne!(own.native_window().id(), native.native_window().id());
        crate::deep_d02_harness::block_on(holder.widget().unrealize()).unwrap();
        assert!(holder.widget().get_window().is_none() && own.is_destroyed());
        window.widget().destroy();
        assert!(native.is_destroyed() && window.widget().get_window().is_none());
    });
}

#[test]
fn configure_event_reports_a_resize_of_the_mapped_toplevel() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let (width, height) = DEFAULT_SIZE;
        window.set_default_size(width, height).unwrap();
        let sizes = NameLog::default();
        let sink = sizes.clone();
        window
            .widget()
            .connect_specific_event(WidgetEventKind::Configure, move |event| {
                if let GdkEventPayload::Configure(area) = event.event.payload() {
                    sink.push(&format!("{}x{}", area.width, area.height));
                }
                false
            })
            .unwrap();
        // Without a window manager the server sends no ConfigureNotify for the first map.
        shown(&stage, &window);
        let native = window.native_adapter().expect("adapter");
        stage.wait(native.resize(RESIZED.0, RESIZED.1)).unwrap();
        let resized = format!("{}x{}", RESIZED.0, RESIZED.1);
        assert!(
            stage.settle_until(|| sizes.count(&resized) >= 1),
            "configure-event: {:?}",
            sizes.names()
        );
        assert!(stage.settle_until(|| {
            let allocation = window.widget().allocation();
            (f64::from(allocation.width), f64::from(allocation.height)) == RESIZED
        }));
        window.widget().destroy();
    });
}

#[test]
fn show_now_returns_after_the_toplevel_map_event() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let log = NameLog::default();
        trace(&window.widget(), "window", &log);
        stage.wait(window.widget().show_now()).unwrap();
        assert!(window.widget().get_mapped());
        assert_eq!(log.count("window:map-event"), 1, "{:?}", log.names());
        stage.wait(window.widget().show_now()).unwrap();
        assert_eq!(
            log.count("window:show"),
            1,
            "a mapped window only shows again"
        );
        let doomed = stage.window("doomed");
        let target = doomed.widget();
        let pending = target.show_now();
        let killer = doomed.widget();
        target
            .connect_native_lifecycle(
                hex_toolkit::widget::WidgetNativeLifecycleKind::Realize,
                false,
                move |_| {
                    killer.destroy();
                },
            )
            .unwrap();
        assert!(
            stage.wait(pending).is_err(),
            "destruction ends the wait with an error"
        );
        window.widget().destroy();
    });
}
