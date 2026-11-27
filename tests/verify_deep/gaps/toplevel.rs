//! Module: hex_toolkit.tests.verify_deep.gaps.toplevel
//! Purpose: Verify GTK 3.24 toplevel show and hide: realize and map (children first) before the
//! show handlers and notify::visible, unmap before hide handlers, map-event only afterwards;
//! show inside handlers, hide during map, present, show_all and gtk_dialog_run; hierarchy-changed
//! by the anchored flag across nested adds, removes and moves, also inside handlers; the default
//! screen of an unrealized window and screen-changed; process_updates on the default background.
//! Created: 2026-11-18
//! Architecture: The d02 Stage (gtk_init on Xvfb) supplies native toplevels and its trace records
//! every lifecycle signal as "label:signal"; offscreen hosts cover the display-less cases. GDK
//! windows for process_updates come from the smoke NativeFixture. Every wait is bounded.

use crate::deep_d02_harness::{
    Nest, QUIET_PERIOD, SETTLE_DEADLINE, Stage, block_on, button, container, entries, only, trace,
};
use crate::fixture::{
    NameLog, NativeFixture, OffscreenHost, bind_text_services, on_scenario_stack,
};
use hex_toolkit::dialog::{DialogWindow, ResponseId};
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::gdk_window::{GdkNativeWindowType, GdkWindowAttr};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::widget::{
    WidgetEventKind, WidgetLifecycleKind, WidgetNativeLifecycleKind as N,
    WidgetParentLifecycleKind as P, WidgetState,
};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;
use hex_toolkit::x11::X11WindowGeometry;
use hex_toolkit::{GdkWindow, GdkWindowDisplay};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

/// The signals of one show or hide that GTK orders synchronously.
const SHOW_SIGNALS: [&str; 6] = ["realize", "map", "unmap", "show", "hide", "notify::visible"];
/// Size of the GDK toplevel painted by process_updates and of its translucent square.
const PAINTED_SIZE: u16 = 64;
const SQUARE_ORIGIN: i64 = 16;
const SQUARE_SIZE: u32 = 16;
/// Half-transparent red; on a visual without alpha it lands flattened over black.
const TRANSLUCENT_RED: RgbaPixel = RgbaPixel::new(u8::MAX, 0, 0, 128);
const FLATTENED_RED: u8 = 128;
/// Rounding slack of one channel step between the flattening and the server readback.
const CHANNEL_SLACK: u8 = 1;

fn mapped_entry(log: &NameLog, entry: &str) -> bool {
    log.names().iter().any(|seen| seen == entry)
}

fn position(log: &NameLog, entry: &str) -> usize {
    let names = log.names();
    names
        .iter()
        .position(|seen| seen == entry)
        .unwrap_or_else(|| panic!("{entry} missing from {names:?}"))
}

/// Records "label:hierarchy-changed" and "label:screen-changed:none|screen" of a widget.
fn trace_hierarchy(widget: &WidgetState, label: &str, log: &NameLog) {
    let (sink, entry) = (log.clone(), format!("{label}:hierarchy-changed"));
    widget
        .connect_parent_lifecycle(P::HierarchyChanged, false, move |_| sink.push(&entry))
        .unwrap();
    let (sink, name) = (log.clone(), label.to_owned());
    widget
        .connect_parent_lifecycle(P::ScreenChanged, false, move |event| {
            let previous = if event.previous_screen.is_some() {
                "screen"
            } else {
                "none"
            };
            sink.push(&format!("{name}:screen-changed:{previous}"));
        })
        .unwrap();
    let (sink, entry) = (log.clone(), format!("{label}:parent-set"));
    widget
        .connect_parent_lifecycle(P::ParentSet, false, move |_| sink.push(&entry))
        .unwrap();
}

fn hierarchy_counts(log: &NameLog, labels: &[&str]) -> Vec<usize> {
    labels
        .iter()
        .map(|label| log.count(&format!("{label}:hierarchy-changed")))
        .collect()
}

#[test]
fn toplevel_show_maps_children_first_before_show_handlers_and_map_event_after() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let window = stage.window("window");
        trace(&window.widget(), "window", &log);
        window.set_child(Some(&nest.owned())).unwrap();
        let seen_mapped = Rc::new(Cell::new(false));
        let probe = seen_mapped.clone();
        window
            .widget()
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Show {
                    probe.set(event.widget.get_mapped());
                }
            })
            .unwrap();
        log.clear();
        window.widget().show().unwrap();
        assert!(seen_mapped.get(), "the show handler sees the mapped window");
        assert_eq!(
            only(&log, &SHOW_SIGNALS),
            entries(&[
                "window:realize",
                "outer:realize",
                "inner:realize",
                "leaf:realize",
                "leaf:map",
                "inner:map",
                "outer:map",
                "window:map",
                "window:show",
                "window:notify::visible",
            ])
        );
        assert!(
            only(&log, &["map-event"]).is_empty(),
            "map-event comes from the server later"
        );
        for widget in nest.widgets() {
            assert!(widget.get_mapped() && widget.is_drawable());
        }
        assert!(stage.settle_until(|| mapped_entry(&log, "window:map-event")));
        stage.settle_for(QUIET_PERIOD);
        assert!(position(&log, "window:notify::visible") < position(&log, "window:map-event"));
        assert_eq!(only(&log, &["map-event"]), entries(&["window:map-event"]));
        assert!(
            window.take_native_error().is_none(),
            "the synchronous presentation succeeded"
        );
        window.widget().destroy();
    });
}

#[test]
fn toplevel_hide_unmaps_before_hide_handlers_and_unmap_event_after() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let window = stage.window("window");
        trace(&window.widget(), "window", &log);
        window.set_child(Some(&nest.owned())).unwrap();
        window.widget().show().unwrap();
        assert!(stage.settle_until(|| mapped_entry(&log, "window:map-event")));
        stage.settle_for(QUIET_PERIOD);
        let seen_mapped = Rc::new(Cell::new(true));
        let probe = seen_mapped.clone();
        window
            .widget()
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Hide {
                    probe.set(event.widget.get_mapped());
                }
            })
            .unwrap();
        log.clear();
        window.widget().hide().unwrap();
        assert!(
            !seen_mapped.get(),
            "the hide handler sees the unmapped window"
        );
        assert_eq!(
            only(&log, &SHOW_SIGNALS),
            entries(&[
                "leaf:unmap",
                "inner:unmap",
                "outer:unmap",
                "window:unmap",
                "window:hide",
                "window:notify::visible",
            ])
        );
        assert!(only(&log, &["unmap-event"]).is_empty());
        for widget in nest.widgets() {
            assert!(!widget.get_mapped() && widget.get_realized());
        }
        assert!(stage.settle_until(|| mapped_entry(&log, "window:unmap-event")));
        // Showing again maps at once on the kept native window.
        log.clear();
        window.widget().show().unwrap();
        assert!(window.widget().get_mapped());
        assert_eq!(
            only(&log, &["realize", "map", "show"]),
            entries(&[
                "leaf:map",
                "inner:map",
                "outer:map",
                "window:map",
                "window:show"
            ])
        );
        window.widget().destroy();
    });
}

#[test]
fn offscreen_toplevel_show_and_hide_map_before_their_handlers() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let offscreen = OffscreenWindow::new().unwrap();
        bind_text_services(&offscreen.widget());
        offscreen.set_child(Some(&nest.owned())).unwrap();
        trace(&offscreen.widget(), "window", &log);
        log.clear();
        offscreen.widget().show().unwrap();
        assert_eq!(
            only(&log, &["map", "show", "notify::visible"]),
            entries(&[
                "leaf:map",
                "inner:map",
                "outer:map",
                "window:map",
                "window:show",
                "window:notify::visible",
            ])
        );
        log.clear();
        offscreen.widget().hide().unwrap();
        assert_eq!(
            only(&log, &["unmap", "hide", "notify::visible"]),
            entries(&[
                "leaf:unmap",
                "inner:unmap",
                "outer:unmap",
                "window:unmap",
                "window:hide",
                "window:notify::visible",
            ])
        );
        assert!(
            only(&log, &["map-event", "unmap-event"]).is_empty(),
            "no server, no map events"
        );
        offscreen.widget().destroy();
    });
}

#[test]
fn show_inside_handlers_maps_before_the_handler_returns_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let (first, second) = (stage.window("first"), stage.window("second"));
        let column = container("column");
        column.widget().show().unwrap();
        let late = button("late");
        column.add(&OwnedWidget::new(late.clone())).unwrap();
        first
            .set_child(Some(&OwnedWidget::new(column.clone())))
            .unwrap();
        for (widget, label) in [
            (first.widget(), "first"),
            (second.widget(), "second"),
            (column.widget(), "column"),
            (late.widget().clone(), "late"),
        ] {
            trace(&widget, label, &log);
        }
        // The first window's map handler shows the second window; its show handler shows a
        // hidden child, which maps at once below the mapped window.
        let (other, inside_mapped) = (second.widget(), Rc::new(Cell::new(false)));
        let probe = inside_mapped.clone();
        first
            .widget()
            .connect_native_lifecycle(N::Map, false, move |_| {
                other.show().unwrap();
                probe.set(other.get_mapped());
            })
            .unwrap();
        let child = late.widget().clone();
        first
            .widget()
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Show {
                    child.show().unwrap();
                    assert!(
                        child.get_mapped(),
                        "a child shown in the handler maps at once"
                    );
                }
            })
            .unwrap();
        log.clear();
        first.widget().show().unwrap();
        assert!(
            inside_mapped.get(),
            "the nested show mapped the second window"
        );
        assert_eq!(
            only(&log, &SHOW_SIGNALS),
            entries(&[
                "first:realize",
                "column:realize",
                "column:map",
                "first:map",
                "second:realize",
                "second:map",
                "second:show",
                "second:notify::visible",
                "first:show",
                "late:realize",
                "late:map",
                "late:show",
                "late:notify::visible",
                "first:notify::visible",
            ])
        );
        assert!(stage.settle_until(|| {
            mapped_entry(&log, "first:map-event") && mapped_entry(&log, "second:map-event")
        }));
        assert!(position(&log, "first:map") < position(&log, "first:map-event"));
        assert!(position(&log, "second:map") < position(&log, "second:map-event"));
        first.widget().destroy();
        second.widget().destroy();
    });
}

#[test]
fn a_map_handler_that_hides_the_toplevel_leaves_it_hidden_and_unmapped_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let window = stage.window("window");
        trace(&window.widget(), "window", &log);
        let fired = Rc::new(Cell::new(false));
        let guard = fired.clone();
        window
            .widget()
            .connect_native_lifecycle(N::Map, false, move |event| {
                if !guard.replace(true) {
                    event.widget.hide().unwrap();
                }
            })
            .unwrap();
        log.clear();
        window.widget().show().unwrap();
        assert!(!window.widget().is_visible() && !window.widget().get_mapped());
        assert!(window.widget().get_realized(), "the window stays realized");
        assert_eq!(
            only(&log, &SHOW_SIGNALS),
            entries(&[
                "window:realize",
                "window:map",
                "window:unmap",
                "window:hide",
                "window:notify::visible",
                "window:show",
                "window:notify::visible",
            ])
        );
        stage.settle_for(QUIET_PERIOD);
        let native = window.widget().get_window().expect("realized window");
        assert!(
            !block_on(native.is_viewable()).unwrap(),
            "the server window ends unmapped"
        );
        // A later show maps normally.
        window.widget().show().unwrap();
        assert!(window.widget().get_mapped());
        assert!(stage.settle_until(|| block_on(native.is_viewable()).unwrap()));
        window.widget().destroy();
    });
}

#[test]
fn present_shows_a_hidden_window_mapped_before_its_show_handler_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let window = stage.window("window");
        window.widget().realize().unwrap();
        let native = window.native_adapter().expect("adapter");
        trace(&window.widget(), "window", &log);
        let seen_mapped = Rc::new(Cell::new(false));
        let probe = seen_mapped.clone();
        window
            .widget()
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Show {
                    probe.set(event.widget.get_mapped());
                }
            })
            .unwrap();
        stage.wait(native.present()).unwrap();
        assert!(
            seen_mapped.get(),
            "gtk_window_present shows through gtk_widget_show"
        );
        assert_eq!(
            only(&log, &["map", "show", "notify::visible"]),
            entries(&["window:map", "window:show", "window:notify::visible"])
        );
        // gtk_window_present of a hidden window only shows it; presenting the shown window
        // activates it (V/probes/gtk-k06/show_focus.c).
        stage.wait(native.present()).unwrap();
        assert!(
            stage.settle_until(|| window.is_active()),
            "present activates"
        );
        assert!(stage.settle_until(|| mapped_entry(&log, "window:map-event")));
        assert!(position(&log, "window:map") < position(&log, "window:map-event"));
        log.clear();
        stage.wait(native.present()).unwrap();
        assert!(
            only(&log, &SHOW_SIGNALS).is_empty(),
            "a shown window is only raised"
        );
        window.widget().destroy();
    });
}

#[test]
fn show_all_on_a_toplevel_shows_children_first_and_maps_everything_at_once() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let (outer, inner, leaf) = (container("outer"), container("inner"), button("leaf"));
        inner.add(&OwnedWidget::new(leaf.clone())).unwrap();
        outer.add(&OwnedWidget::new(inner.clone())).unwrap();
        let window = stage.window("window");
        window
            .set_child(Some(&OwnedWidget::new(outer.clone())))
            .unwrap();
        for (widget, label) in [
            (window.widget(), "window"),
            (outer.widget(), "outer"),
            (inner.widget(), "inner"),
            (leaf.widget().clone(), "leaf"),
        ] {
            trace(&widget, label, &log);
        }
        window.widget().show_all().unwrap();
        for widget in [outer.widget(), inner.widget(), leaf.widget().clone()] {
            assert!(widget.is_visible() && widget.get_mapped());
        }
        assert_eq!(
            only(&log, &["show", "map"]),
            entries(&[
                "leaf:show",
                "inner:show",
                "outer:show",
                "leaf:map",
                "inner:map",
                "outer:map",
                "window:map",
                "window:show",
            ])
        );
        assert!(stage.settle_until(|| mapped_entry(&log, "window:map-event")));
        window.widget().destroy();
    });
}

#[test]
fn dialog_run_maps_before_the_show_handler_and_ends_on_a_map_event_response() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let environment = stage.runtime.window_environment();
        let dialog = DialogWindow::with_environment(Some("toplevel"), false, &environment).unwrap();
        dialog.add_button("_OK", ResponseId::OK).unwrap();
        let window = dialog.window().widget();
        bind_text_services(&window);
        let log = NameLog::default();
        trace(&window, "dialog", &log);
        let seen_mapped = Rc::new(Cell::new(false));
        let probe = seen_mapped.clone();
        window
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Show {
                    probe.set(event.widget.get_mapped());
                }
            })
            .unwrap();
        // The response comes from the map-event the nested loop dispatches.
        let responder = Rc::new(RefCell::new(Some(dialog.clone())));
        let source = responder.clone();
        window
            .connect_specific_event(WidgetEventKind::Map, move |_| {
                if let Some(dialog) = source.borrow_mut().take() {
                    dialog.response(ResponseId::OK).unwrap();
                }
                false
            })
            .unwrap();
        let started = Instant::now();
        let response = dialog.run_default().unwrap();
        assert!(started.elapsed() < SETTLE_DEADLINE, "the run ends promptly");
        assert_eq!(response, ResponseId::OK);
        assert!(seen_mapped.get(), "gtk_dialog_run shows the dialog mapped");
        assert!(
            position(&log, "dialog:map") < position(&log, "dialog:show")
                && position(&log, "dialog:show") < position(&log, "dialog:map-event")
        );
        assert!(
            window.is_visible() && window.get_mapped(),
            "gtk_dialog_run leaves the dialog shown after the response"
        );
        assert!(responder.borrow().is_none());
        window.hide().unwrap();
        assert!(!window.get_mapped(), "hiding the dialog unmaps it at once");
        window.destroy();
    });
}

#[test]
fn hierarchy_changed_follows_anchoring_across_nested_adds_removes_and_moves() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = container("column");
        let host = OffscreenHost::new();
        host.map(&OwnedWidget::new(column.clone()));
        let nest = Nest::new(&NameLog::default());
        let spare = container("spare");
        spare.widget().show().unwrap();
        let labels = ["outer", "inner", "leaf", "spare"];
        for (widget, label) in nest
            .widgets()
            .into_iter()
            .chain([spare.widget()])
            .zip(labels)
        {
            trace_hierarchy(&widget, label, &log);
        }
        column.add(&nest.owned()).unwrap();
        assert_eq!(hierarchy_counts(&log, &labels), [1, 1, 1, 0]);
        let inner = OwnedWidget::new(nest.inner.clone());
        nest.outer.remove(&inner).unwrap();
        assert_eq!(
            hierarchy_counts(&log, &labels),
            [1, 2, 2, 0],
            "leaving the toplevel"
        );
        spare.add(&inner).unwrap();
        assert_eq!(
            hierarchy_counts(&log, &labels),
            [1, 2, 2, 0],
            "an unanchored move changes nothing"
        );
        column.add(&OwnedWidget::new(spare.clone())).unwrap();
        assert_eq!(hierarchy_counts(&log, &labels), [1, 3, 3, 1]);
        let leaf = OwnedWidget::new(nest.leaf.clone());
        nest.inner.remove(&leaf).unwrap();
        nest.outer.add(&leaf).unwrap();
        assert_eq!(
            hierarchy_counts(&log, &labels),
            [1, 3, 5, 1],
            "a move inside the toplevel unanchors and anchors again"
        );
        assert!(
            only(&log, &["screen-changed:none", "screen-changed:screen"]).is_empty(),
            "an offscreen host without a display has no screen"
        );
        assert!(nest.leaf.widget().get_mapped() && nest.inner.widget().get_mapped());
        host.unmap_and_destroy(&OwnedWidget::new(column.clone()));
    });
}

#[test]
fn children_added_or_removed_in_hierarchy_handlers_follow_the_anchored_flag() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = container("column");
        let host = OffscreenHost::new();
        host.map(&OwnedWidget::new(column.clone()));
        let nest = Nest::new(&NameLog::default());
        let late = button("late");
        late.widget().show().unwrap();
        for (widget, label) in nest
            .widgets()
            .into_iter()
            .chain([late.widget().clone()])
            .zip(["outer", "inner", "leaf", "late"])
        {
            trace_hierarchy(&widget, label, &log);
        }
        // inner's hierarchy-changed adds a child: inner is anchored already, so the child is
        // anchored by its own set_parent and the recursion then skips it.
        let (target, child) = (nest.inner.downgrade(), late.clone());
        let added = Rc::new(Cell::new(false));
        let guard = added.clone();
        nest.inner
            .widget()
            .connect_parent_lifecycle(P::HierarchyChanged, false, move |_| {
                if !guard.replace(true) {
                    let inner = target.upgrade().unwrap();
                    inner.add(&OwnedWidget::new(child.clone())).unwrap();
                }
            })
            .unwrap();
        column.add(&nest.owned()).unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "outer:parent-set",
                "outer:hierarchy-changed",
                "inner:hierarchy-changed",
                "late:parent-set",
                "late:hierarchy-changed",
                "leaf:hierarchy-changed",
            ])
        );
        assert!(
            late.widget().get_mapped(),
            "the late child maps with the subtree"
        );
        // Unanchoring: inner's handler removes leaf after inner's flag cleared, so unparent does
        // not propagate and leaf hears only parent-set; the recursion no longer finds it.
        let (target, child) = (nest.inner.downgrade(), nest.leaf.clone());
        let removed = Rc::new(Cell::new(false));
        let guard = removed.clone();
        nest.inner
            .widget()
            .connect_parent_lifecycle(P::HierarchyChanged, false, move |_| {
                if !guard.replace(true) {
                    let inner = target.upgrade().unwrap();
                    inner.remove(&OwnedWidget::new(child.clone())).unwrap();
                }
            })
            .unwrap();
        log.clear();
        column.remove(&nest.owned()).unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "outer:parent-set",
                "outer:hierarchy-changed",
                "inner:hierarchy-changed",
                "leaf:parent-set",
                "late:hierarchy-changed",
            ])
        );
        assert!(nest.leaf.widget().container_parent().is_none());
        // Anchoring the subtree again reaches each remaining node once.
        log.clear();
        let fresh = OffscreenHost::new();
        let owned = nest.owned();
        fresh.map(&owned);
        assert_eq!(
            hierarchy_counts(&log, &["outer", "inner", "late"]),
            [1, 1, 1]
        );
        assert!(late.widget().get_mapped());
        fresh.unmap_and_destroy(&owned);
        nest.leaf.widget().destroy();
        host.unmap_and_destroy(&OwnedWidget::new(column.clone()));
    });
}

#[test]
fn an_unrealized_window_has_the_default_screen_and_adds_emit_screen_changed_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let window = stage.window("window");
        let screen = window
            .get_screen()
            .expect("an unrealized window has a screen");
        let default = stage
            .runtime
            .display_manager()
            .get_default_screen()
            .expect("the display has a default screen");
        assert_eq!(screen.get_root_window(), default.get_root_window());
        assert!(!window.widget().get_realized());
        let log = NameLog::default();
        let nest = Nest::new(&NameLog::default());
        for widget in nest.widgets() {
            trace_hierarchy(&widget, &widget.get_name(), &log);
        }
        window.set_child(Some(&nest.owned())).unwrap();
        assert!(!window.widget().get_realized(), "adding does not realize");
        assert_eq!(
            log.names(),
            entries(&[
                "outer:parent-set",
                "outer:hierarchy-changed",
                "outer:screen-changed:none",
                "inner:hierarchy-changed",
                "inner:screen-changed:none",
                "leaf:hierarchy-changed",
                "leaf:screen-changed:none",
            ])
        );
        log.clear();
        nest.outer
            .remove(&OwnedWidget::new(nest.inner.clone()))
            .unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "inner:parent-set",
                "inner:hierarchy-changed",
                "inner:screen-changed:screen",
                "leaf:hierarchy-changed",
                "leaf:screen-changed:screen",
            ]),
            "leaving the window passes its default screen as the previous one"
        );
        log.clear();
        let column = container("column");
        column.add(&OwnedWidget::new(nest.inner.clone())).unwrap();
        assert_eq!(log.names(), entries(&["inner:parent-set"]));
        window.widget().destroy();
        column.widget().destroy();
    });
}

#[test]
fn process_updates_paints_the_default_transparent_background_on_a_truecolor_visual() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let windows = GdkWindowDisplay::from_native(fixture.display()).unwrap();
        let attributes = GdkWindowAttr {
            width: i32::from(PAINTED_SIZE),
            height: i32::from(PAINTED_SIZE),
            event_mask: GdkEventMask::STRUCTURE,
            window_type: GdkNativeWindowType::Toplevel,
            ..GdkWindowAttr::default()
        };
        let top = block_on(GdkWindow::new(&windows, None, &attributes)).unwrap();
        let draws = Rc::new(Cell::new(0));
        let counter = draws.clone();
        top.connect_draw(move |draw| {
            counter.set(counter.get() + 1);
            let square =
                PixelRect::new(SQUARE_ORIGIN, SQUARE_ORIGIN, SQUARE_SIZE, SQUARE_SIZE).unwrap();
            draw.context.fill(square, TRANSLUCENT_RED).unwrap();
        });
        block_on(top.show()).unwrap();
        let deadline = Instant::now() + SETTLE_DEADLINE;
        while !block_on(top.is_viewable()).unwrap() {
            assert!(Instant::now() < deadline, "the window becomes viewable");
            fixture.pump_until(|| true);
        }
        block_on(top.invalidate_rect(None, false)).unwrap();
        block_on(top.process_updates(true)).expect("the default background paints");
        assert_eq!(draws.get(), 1);
        assert!(
            block_on(top.get_update_area()).unwrap().is_empty(),
            "process_updates consumes the damage"
        );
        let whole = X11WindowGeometry {
            x: 0,
            y: 0,
            width: PAINTED_SIZE,
            height: PAINTED_SIZE,
        };
        let image = block_on(top.read_image(whole)).unwrap();
        assert_eq!(
            image.pixel(0, 0),
            Some(RgbaPixel::BLACK),
            "the transparent background is black without alpha"
        );
        let inside = image
            .pixel(SQUARE_ORIGIN as u32 + 1, SQUARE_ORIGIN as u32 + 1)
            .unwrap();
        assert!(
            inside.red.abs_diff(FLATTENED_RED) <= CHANNEL_SLACK
                && inside.green == 0
                && inside.blue == 0
                && inside.alpha == u8::MAX,
            "the translucent fill is flattened over black: {inside:?}"
        );
        block_on(top.destroy()).unwrap();
    });
}
