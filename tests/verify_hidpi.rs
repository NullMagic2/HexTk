//! Module: hex_toolkit.tests.verify_hidpi
//! Purpose: Verify live fractional backing scales, widget invalidation and native output policy.
//! Created: 2026-11-24
//! Architecture: Uses private Xvfb servers and real native queries; never reads or changes the
//! user's desktop. Shared GDK fixtures own server lifetime and bounded native waits.

#[path = "verify_gdk/fakes.rs"]
mod fakes;

use fakes::{FakeSession, FakeX};
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::gdk_window::{
    GdkNativeWindowType, GdkWindowAttr, GdkWindowParent, GdkWindowRegion,
};
use hex_toolkit::x11::outputs::X11OutputOptions;
use hex_toolkit::{
    EventRuntime, GdkWindow, GdkWindowDisplay, Label, OwnedWidget, PixelRect, ScaleFactor, Window,
    WindowEnvironment, WindowNativeServices,
};
use std::cell::RefCell;
use std::rc::Rc;

const LOGICAL_WIDTH: i32 = 240;
const LOGICAL_HEIGHT: i32 = 80;

fn scale(numerator: u32, denominator: u32) -> ScaleFactor {
    ScaleFactor::new(numerator, denominator).unwrap()
}

fn host(session: &FakeSession) -> (Window, Label) {
    let environment = WindowEnvironment::new();
    environment.set_native_services(Some(WindowNativeServices {
        displays: session.manager.clone(),
        events: EventRuntime::new(session.context.clone()),
    }));
    let window = Window::with_environment(&environment).unwrap();
    window
        .set_default_size(LOGICAL_WIDTH, LOGICAL_HEIGHT)
        .unwrap();
    let label = Label::new("12:34");
    label.widget().show().unwrap();
    window
        .set_child(Some(&OwnedWidget::new(label.clone())))
        .unwrap();
    window.widget().show().unwrap();
    assert!(window.take_native_error().is_none());
    assert!(window.widget().get_realized());
    (window, label)
}

#[test]
fn fractional_changes_notify_widgets_and_preserve_logical_window_size() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let (window, label) = host(&session);
    let native = window.widget().get_window().unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    label.widget().connect_scale_changed(move |event| {
        sink.borrow_mut().push((event.previous, event.current));
        assert_eq!(event.widget.get_scale_factor().unwrap(), event.current);
    });
    let integers = Rc::new(RefCell::new(Vec::new()));
    let sink = integers.clone();
    label
        .widget()
        .connect_notify(Some("scale-factor"), move |_| {
            sink.borrow_mut().push("scale-factor");
        });
    for target in [scale(5, 4), scale(3, 2), scale(2, 1), scale(1, 1)] {
        assert!(native.set_scale_factor(target).unwrap());
        assert_eq!(label.widget().get_scale_factor().unwrap(), target);
        assert!(label.widget().take_scale_error().is_none());
        assert!(window.take_native_error().is_none());
        let geometry = session.run(native.get_geometry()).unwrap();
        assert_eq!(
            i64::from(geometry.native.geometry.width),
            target.snap_edge(i64::from(LOGICAL_WIDTH)).unwrap()
        );
        assert_eq!(
            i64::from(geometry.native.geometry.height),
            target.snap_edge(i64::from(LOGICAL_HEIGHT)).unwrap()
        );
        assert_eq!(window.widget().allocation().width, LOGICAL_WIDTH);
        assert_eq!(window.widget().allocation().height, LOGICAL_HEIGHT);
    }
    assert_eq!(
        seen.borrow().len(),
        4,
        "125% -> 150% must notify even though both integer scales are 2"
    );
    assert_eq!(
        integers.borrow().len(),
        2,
        "GTK compatibility only changes 1 -> 2 -> 1"
    );
    assert!(!native.set_scale_factor(scale(1, 1)).unwrap());
    assert_eq!(seen.borrow().len(), 4);
    window.widget().destroy();
    assert!(native.set_scale_factor(scale(2, 1)).is_err());
}

#[test]
fn native_subtree_commits_before_callbacks_and_retires_old_paint_contexts() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let parent = session.toplevel(20, 30, 100, 80);
    let windows = GdkWindowDisplay::from_native(&session.display).unwrap();
    let child = session
        .run(GdkWindow::new(
            &windows,
            Some(&GdkWindowParent::Window(parent.clone())),
            &GdkWindowAttr {
                x: Some(10),
                y: Some(10),
                width: 20,
                height: 20,
                window_type: GdkNativeWindowType::Child,
                ..GdkWindowAttr::default()
            },
        ))
        .unwrap();
    let frame = session
        .run(parent.begin_draw_frame(&GdkWindowRegion::new([
            PixelRect::new(0, 0, 100, 80).unwrap(),
        ])))
        .unwrap();
    let cairo = frame.get_cairo_context().unwrap();
    let sibling = child.clone();
    parent.connect_scale_changed(move |change| {
        assert_eq!(sibling.get_scale_factor(), change.current);
    });
    parent.set_scale_factor(scale(3, 2)).unwrap();
    assert!(!frame.is_valid());
    assert!(
        cairo.paint().is_err(),
        "an old transformation cannot paint into the new frame"
    );
    assert!(session.run(parent.end_draw_frame(frame)).is_err());
    let replacement = session
        .run(parent.begin_draw_frame(&GdkWindowRegion::new([
            PixelRect::new(0, 0, 100, 80).unwrap(),
        ])))
        .unwrap();
    assert!(replacement.is_valid());
    session.run(parent.end_draw_frame(replacement)).unwrap();
    session.run(parent.destroy()).unwrap();
}

#[test]
fn output_refresh_updates_followers_and_leaves_explicit_native_scales_pinned() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let follower = session.toplevel(20, 20, 100, 80);
    let pinned = session.toplevel(150, 20, 100, 80);
    pinned.set_scale_factor(scale(7, 4)).unwrap();
    session.run(follower.set_follow_output_scale(true)).unwrap();
    for target in [scale(5, 4), scale(3, 2), scale(2, 1), scale(1, 1)] {
        session
            .run(session.display.refresh_outputs(X11OutputOptions {
                default_scale: target,
                ..X11OutputOptions::default()
            }))
            .unwrap();
        assert_eq!(follower.get_scale_factor(), target);
        assert_eq!(pinned.get_scale_factor(), scale(7, 4));
    }
    session
        .run(follower.set_follow_output_scale(false))
        .unwrap();
    session
        .run(session.display.refresh_outputs(X11OutputOptions {
            default_scale: scale(3, 1),
            ..X11OutputOptions::default()
        }))
        .unwrap();
    assert_eq!(follower.get_scale_factor(), scale(1, 1));
    assert_eq!(follower.get_events(), GdkEventMask::default());
}

#[test]
fn pointer_coordinates_use_the_current_fractional_scale_and_shared_root_space() {
    use hex_toolkit::x11::{X11Event, X11EventKind, X11InputEvent, X11InputKind};
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = session.toplevel(20, 30, 100, 80);
    let event = X11Event {
        sequence: Some(1),
        synthetic: false,
        kind: X11EventKind::Input(X11InputEvent {
            kind: X11InputKind::Motion,
            detail: 0,
            time_ms: 10,
            root: session.display.get_default_screen().get_root_window().id(),
            window: window.native_window().id(),
            child: 0,
            root_x: 50,
            root_y: 60,
            x: 30,
            y: 30,
            state: 0,
            same_screen: true,
        }),
    };
    for (target, position) in [
        (scale(5, 4), 24.0),
        (scale(3, 2), 20.0),
        (scale(2, 1), 15.0),
    ] {
        window.set_scale_factor(target).unwrap();
        let translated = window.translate_motion_event(&event).unwrap().unwrap();
        assert_eq!(
            translated
                .get_coords()
                .map(|point| (point.x, point.y))
                .unwrap(),
            (position, position)
        );
        assert_eq!(
            translated
                .get_root_coords()
                .map(|point| (point.x, point.y))
                .unwrap(),
            (50.0, 60.0)
        );
    }
}

#[path = "../examples/xfce_clock/component.rs"]
mod clock_component;

#[test]
fn migrated_clock_updates_one_timestamp_and_preserves_upstream_layout_choices() {
    use clock_component::{DigitalClock, DigitalLayout};
    use hex_toolkit::local_time::{LocalTimeZone, LocaleTime};
    let clock = DigitalClock::new(DigitalLayout::DateTime, true).unwrap();
    clock
        .refresh_at(0, &LocalTimeZone::utc(), &LocaleTime::c_locale())
        .unwrap();
    assert_eq!(clock.time.text(), "00:00:00");
    assert_eq!(clock.date.text(), "1970-01-01");
    clock
        .refresh_at(-1, &LocalTimeZone::utc(), &LocaleTime::c_locale())
        .unwrap();
    assert_eq!(clock.time.text(), "23:59:59");
    assert_eq!(clock.date.text(), "1969-12-31");
    clock.set_layout(DigitalLayout::Time).unwrap();
    assert!(clock.time.widget().is_visible());
    assert!(!clock.date.widget().is_visible());
    clock.set_layout(DigitalLayout::Date).unwrap();
    assert!(!clock.time.widget().is_visible());
    assert!(clock.date.widget().is_visible());
    clock.set_layout(DigitalLayout::TimeDate).unwrap();
    assert!(clock.time.widget().is_visible() && clock.date.widget().is_visible());
}

#[test]
fn migrated_clock_renders_at_native_fractional_resolutions() {
    use clock_component::{DigitalClock, DigitalLayout};
    use hex_toolkit::local_time::{LocalTimeZone, LocaleTime};
    use hex_toolkit::surface::{CpuSurface, RgbaPixel};
    use hex_toolkit::widget::WidgetDrawContext;
    use hex_toolkit::{PixelDimensions, Renderer};
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let (window, _) = host(&session);
    let clock = DigitalClock::new(DigitalLayout::DateTime, true).unwrap();
    clock
        .refresh_at(0, &LocalTimeZone::utc(), &LocaleTime::c_locale())
        .unwrap();
    window.widget().hide().unwrap();
    window
        .set_child(Some(&OwnedWidget::new(clock.root.clone())))
        .unwrap();
    window.widget().show().unwrap();
    assert!(clock.time.widget().is_drawable() && clock.date.widget().is_drawable());
    let native = window.widget().get_window().unwrap();
    for target in [scale(1, 1), scale(5, 4), scale(3, 2), scale(2, 1)] {
        native.set_scale_factor(target).unwrap();
        assert!(window.take_native_error().is_none());
        window
            .widget()
            .size_allocate(hex_toolkit::geometry::GdkRectangle {
                x: 0,
                y: 0,
                width: LOGICAL_WIDTH,
                height: LOGICAL_HEIGHT,
            })
            .unwrap();
        let width = target.snap_edge(i64::from(LOGICAL_WIDTH)).unwrap() as u32;
        let height = target.snap_edge(i64::from(LOGICAL_HEIGHT)).unwrap() as u32;
        let pixels = Rc::new(RefCell::new(
            CpuSurface::new(
                PixelDimensions::new(width, height).unwrap(),
                RgbaPixel::WHITE,
            )
            .unwrap(),
        ));
        let context = WidgetDrawContext::new(
            pixels.clone(),
            PixelRect::new(0, 0, LOGICAL_WIDTH as u32, LOGICAL_HEIGHT as u32).unwrap(),
        )
        .with_scale(target)
        .unwrap()
        .with_renderer(Renderer::software());
        window.widget().draw_checked(&context).unwrap();
        assert!(clock.time.take_render_error().is_none());
        assert!(clock.date.take_render_error().is_none());
        let image = pixels.borrow();
        assert!(
            image
                .pixels()
                .iter()
                .any(|pixel| *pixel != RgbaPixel::WHITE),
            "the migrated component paints actual pixels at the requested scale"
        );
        let colors: std::collections::BTreeSet<_> = image
            .pixels()
            .iter()
            .map(|pixel| (pixel.red, pixel.green, pixel.blue, pixel.alpha))
            .collect();
        assert!(
            colors.len() > 4,
            "text must include rasterized glyph coverage, not only a cleared background"
        );
        if let Some(directory) = std::env::var_os("HEXTK_HIDPI_ARTIFACTS") {
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).unwrap();
            let png = hex_toolkit::png::encode_png_rgba(
                image.dimensions(),
                image.pixels(),
                hex_toolkit::RgbProfile::Srgb,
                hex_toolkit::png::PngEncodeOptions::default(),
            )
            .unwrap();
            std::fs::write(
                directory.join(format!(
                    "clock-{}-{}.png",
                    target.numerator(),
                    target.denominator()
                )),
                png.bytes(),
            )
            .unwrap();
        }
    }
    window.widget().destroy();
}

#[test]
fn native_output_property_events_update_existing_windows_without_manual_refresh() {
    use hex_toolkit::x11_worker::{X11Operation, X11OperationResult};
    use std::time::{Duration, Instant};
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let (window, label) = host(&session);
    let native = window.widget().get_window().unwrap();
    assert!(native.follows_output_scale());
    let discovered = session
        .display
        .worker()
        .submit(X11Operation::DiscoverOutputs(X11OutputOptions::default()))
        .unwrap();
    let id = match session.run(discovered).unwrap() {
        X11OperationResult::OutputsDiscovered(snapshot) => snapshot.outputs[0].id,
        other => panic!("output discovery: {other:?}"),
    };
    let queues = session.manager.event_queues();
    for target in [scale(5, 4), scale(3, 2), scale(2, 1), scale(1, 1)] {
        let changed = session
            .display
            .worker()
            .submit(X11Operation::SetOutputScale {
                output: id,
                scale: target,
            })
            .unwrap();
        assert!(matches!(
            session.run(changed),
            Ok(X11OperationResult::OutputScaleSet)
        ));
        let deadline = Instant::now() + Duration::from_secs(5);
        while native.get_scale_factor() != target && Instant::now() < deadline {
            if session.run(session.display.has_pending()).unwrap() {
                session
                    .run(session.display.translate_next_native(&queues))
                    .unwrap();
            }
            session.context.iteration().unwrap();
        }
        assert_eq!(native.get_scale_factor(), target);
        assert_eq!(label.widget().get_scale_factor().unwrap(), target);
        let geometry = session.run(native.get_geometry()).unwrap();
        assert_eq!(
            i64::from(geometry.native.geometry.width),
            target.snap_edge(i64::from(LOGICAL_WIDTH)).unwrap()
        );
        assert!(window.take_native_error().is_none());
    }
    window.widget().destroy();
}

#[test]
fn reentrant_scale_changes_stop_superseded_callback_delivery() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = session.toplevel(0, 0, 100, 80);
    let nested = window.clone();
    window.connect_scale_changed(move |event| {
        if event.current == scale(5, 4) {
            nested.set_scale_factor(scale(3, 2)).unwrap();
        }
    });
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    window.connect_scale_changed(move |event| {
        assert_eq!(event.window.get_scale_factor(), event.current);
        sink.borrow_mut().push(event.current);
    });
    window.set_scale_factor(scale(5, 4)).unwrap();
    assert_eq!(window.get_scale_factor(), scale(3, 2));
    assert_eq!(*seen.borrow(), [scale(3, 2)]);
}
