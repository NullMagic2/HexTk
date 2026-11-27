//! Module: hex_toolkit.tests.verify_smoke.s03.display
//! Purpose: Smoke the GDK display objects on the Xvfb server: Display, Screen, Monitor, Visual,
//! AppLaunchContext and Cursor.
//! Created: 2026-11-16
//! Architecture: Every test opens its own connection through the shared NativeFixture; native
//! requests run as futures on the fixture context with the fixture timeout. Xvfb serves one
//! 1280x1024 depth-24 screen, so geometry and visual expectations follow that configuration.

use crate::fixture::{NATIVE_TIMEOUT, NativeFixture, on_scenario_stack};
use hex_toolkit::gdk_desktop::{
    GDK_CURRENT_TIME, GdkAppLaunchContext, GdkAppLaunchProperty, GdkByteOrder, GdkCursor,
    GdkCursorProperty, GdkCursorPropertyValue, GdkCursorSurface, GdkCursorTheme, GdkCursorType,
    GdkFontHintStyle, GdkFontOptions, GdkLaunchIcon, GdkMonitorProperty, GdkMonitorValue,
    GdkScreenTextProperty, GdkVisualType,
};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::x11::{X11Event, X11EventKind};
use std::cell::Cell;
use std::future::Future;
use std::rc::Rc;

const SCREEN_WIDTH: f64 = 1280.0;
const SCREEN_HEIGHT: f64 = 1024.0;
const SCREEN_DEPTH: i32 = 24;
const BITS_PER_RGB: i32 = 8;
const RED_MASK: u32 = 0x00ff_0000;
const RED_SHIFT: u32 = 16;
const COLOR_PRECISION: u32 = 8;
const PROBE_POINT: f64 = 10.0;
const OUTSIDE_HOTSPOT: [f64; 2] = [9.0, 0.0];
const WARP_POINT: (i16, i16) = (40, 30);
const DPI: f64 = 120.0;
const DOUBLE_CLICK_TIME: u32 = 321;
const DOUBLE_CLICK_DISTANCE: u32 = 7;
const LAUNCH_DESKTOP: i32 = 2;
const LAUNCH_TIME: u32 = 1234;
const CURSOR_SIDE: u32 = 4;
const CURSOR_HOTSPOT: [f64; 2] = [1.0, 2.0];
const CURSOR_PIXEL: RgbaPixel = RgbaPixel {
    red: 0,
    green: 0,
    blue: 0,
    alpha: u8::MAX,
};

fn run<T>(fixture: &NativeFixture, future: impl Future<Output = T>) -> T {
    fixture
        .context
        .wait_future(future, NATIVE_TIMEOUT)
        .expect("native request finishes in time")
}

#[test]
fn display_identity_screens_and_capabilities() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().clone();
        let name = std::env::var("DISPLAY").unwrap();
        assert_eq!(display.get_name(), name);
        assert!(!display.is_closed());
        assert!(
            fixture
                .manager()
                .get_default_display()
                .is_some_and(|default| default.get_name() == name),
            "the first opened display becomes the default"
        );
        let reopened = run(
            &fixture,
            fixture.manager().open_default_display(
                hex_toolkit::toolkit_init::xauthority_cookie(&name),
                NATIVE_TIMEOUT,
            ),
        )
        .unwrap();
        assert_eq!(reopened.get_name(), name);

        assert_eq!(display.get_n_screens(), 1);
        assert!(display.get_screen(0).is_some() && display.get_screen(1).is_none());
        assert_eq!(display.get_default_screen().get_number(), 0);
        assert!(display.get_n_monitors() >= 1);
        assert!(display.get_monitor(0).is_some());
        assert!(display.get_monitor(display.get_n_monitors()).is_none());
        let _ = display.get_primary_monitor();
        assert!(
            display
                .get_monitor_at_point(PROBE_POINT, PROBE_POINT)
                .is_some()
        );

        run(&fixture, display.sync()).unwrap();
        run(&fixture, display.flush()).unwrap();
        run(&fixture, display.beep()).unwrap();
        assert!(
            run(&fixture, display.supports_shapes()).unwrap(),
            "Xvfb has SHAPE"
        );
        assert!(run(&fixture, display.supports_input_shapes()).unwrap());
        run(&fixture, display.supports_composite()).unwrap();
        run(&fixture, display.supports_selection_notification()).unwrap();
        assert!(
            !run(&fixture, display.supports_clipboard_persistence()).unwrap(),
            "no clipboard manager runs under Xvfb"
        );
        run(&fixture, display.supports_cursor_alpha()).unwrap();
        run(&fixture, display.supports_cursor_color()).unwrap();
        let (max_width, max_height) = run(&fixture, display.get_maximal_cursor_size()).unwrap();
        assert!(max_width > 0 && max_height > 0);
        let (width, height) = display.get_default_cursor_size().unwrap();
        assert!(width > 0 && width == height);

        let identity = display.identity();
        identity.set_double_click_time(DOUBLE_CLICK_TIME).unwrap();
        identity
            .set_double_click_distance(DOUBLE_CLICK_DISTANCE)
            .unwrap();
        let policy = identity.double_click_policy();
        assert_eq!(policy.time_ms, DOUBLE_CLICK_TIME);
        assert_eq!(policy.distance, DOUBLE_CLICK_DISTANCE);

        assert!(display.get_app_launch_context().is_ok());
        run(&fixture, display.notify_startup_complete("smoke-s03")).unwrap();
        assert!(run(&fixture, display.get_default_group()).is_ok());
    });
}

#[test]
fn display_pointer_seats_and_event_queue() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().clone();
        assert!(!display.pointer_is_grabbed().unwrap());
        let seat = display.get_default_seat().expect("Xvfb has a seat");
        assert!(!display.list_seats().is_empty());
        let pointer = seat.get_pointer().expect("the seat has a pointer");
        assert!(!display.device_is_grabbed(&pointer).unwrap());
        let _ = (display.list_devices(), display.get_device_manager());
        run(&fixture, display.pointer_ungrab(GDK_CURRENT_TIME)).unwrap();
        run(&fixture, display.keyboard_ungrab(GDK_CURRENT_TIME)).unwrap();

        run(
            &fixture,
            display.warp_pointer(0, WARP_POINT.0, WARP_POINT.1),
        )
        .unwrap();
        run(&fixture, display.sync()).unwrap();
        let position = run(&fixture, display.get_pointer()).unwrap();
        assert_eq!(
            (position.x, position.y),
            (i32::from(WARP_POINT.0), i32::from(WARP_POINT.1))
        );
        assert!(run(&fixture, display.get_window_at_pointer()).is_ok());

        let root = display.get_default_screen().get_root_window().id();
        let event = X11Event {
            sequence: Some(0),
            synthetic: true,
            kind: X11EventKind::Expose {
                window: root,
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                remaining: 0,
            },
        };
        display.put_event(event.clone()).unwrap();
        assert!(run(&fixture, display.has_pending()).unwrap());
        assert_eq!(
            run(&fixture, display.peek_event()).unwrap(),
            Some(event.clone())
        );
        assert_eq!(run(&fixture, display.get_event()).unwrap(), Some(event));

        let closes = Rc::new(Cell::new(0));
        let counter = closes.clone();
        display.connect_closed(move |_| counter.set(counter.get() + 1));
        display.close();
        assert!(display.is_closed());
        assert_eq!(closes.get(), 1, "closed is emitted once");
        display.close();
        assert_eq!(closes.get(), 1);
        assert!(
            run(&fixture, display.sync()).is_err(),
            "a closed display refuses requests"
        );
    });
}

#[test]
fn screen_geometry_visuals_and_text_settings() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().clone();
        let screen = display.get_default_screen();
        assert_eq!(screen.get_display(), display.identity());
        assert_eq!(screen.get_number(), 0);
        assert!(screen.make_display_name().starts_with(display.get_name()));
        assert_eq!(screen.get_width(), SCREEN_WIDTH);
        assert_eq!(screen.get_height(), SCREEN_HEIGHT);
        assert!(screen.get_width_mm() > 0 && screen.get_height_mm() > 0);
        let manager = fixture.manager();
        assert!(manager.get_default_screen().is_some());
        assert_eq!(manager.screen_width().unwrap(), SCREEN_WIDTH);
        assert_eq!(manager.screen_height().unwrap(), SCREEN_HEIGHT);
        assert_eq!(manager.screen_width_mm().unwrap(), screen.get_width_mm());
        assert_eq!(manager.screen_height_mm().unwrap(), screen.get_height_mm());

        assert!(screen.get_n_monitors() >= 1);
        let geometry = screen.get_monitor_geometry(0).unwrap();
        assert_eq!(
            (geometry.width, geometry.height),
            (SCREEN_WIDTH, SCREEN_HEIGHT)
        );
        assert!(screen.get_monitor_workarea(0).unwrap().width <= SCREEN_WIDTH);
        assert!(screen.get_monitor_width_mm(0).is_some());
        assert!(screen.get_monitor_height_mm(0).is_some());
        assert!(screen.get_monitor_plug_name(0).is_some());
        assert_eq!(
            screen.get_monitor_scale_factor(0),
            Some(ScaleFactor::new(1, 1).unwrap())
        );
        assert!(
            screen
                .get_monitor_geometry(screen.get_n_monitors())
                .is_none()
        );
        assert_eq!(
            screen.get_monitor_at_point(PROBE_POINT, PROBE_POINT),
            Some(0)
        );
        let _ = screen.get_primary_monitor();
        assert!(!screen.is_composited(), "no compositing manager runs");

        let system = screen.get_system_visual();
        assert_eq!(system.get_depth(), SCREEN_DEPTH);
        assert!(!screen.list_visuals().is_empty());
        let _ = screen.get_rgba_visual();
        assert!(run(&fixture, screen.get_active_window()).unwrap().is_none());
        assert!(run(&fixture, screen.get_window_stack()).unwrap().is_empty());
        assert!(run(&fixture, screen.get_toplevel_windows()).is_ok());
        let _ = run(&fixture, screen.get_setting("gtk-double-click-time"));

        let changes = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = changes.clone();
        screen.connect_text_notify(move |change| sink.borrow_mut().push(change.property));
        for _ in 0..2 {
            screen.set_resolution(DPI).unwrap();
        }
        assert_eq!(screen.get_resolution(), DPI);
        let options = Rc::new(GdkFontOptions {
            hint_style: GdkFontHintStyle::Full,
            ..GdkFontOptions::default()
        });
        for _ in 0..2 {
            screen.set_font_options(Some(&options)).unwrap();
        }
        assert_eq!(screen.get_font_options().as_deref(), Some(&*options));
        let count = |property| {
            changes
                .borrow()
                .iter()
                .filter(|seen| **seen == property)
                .count()
        };
        assert_eq!(count(GdkScreenTextProperty::Resolution), 1);
        assert_eq!(
            count(GdkScreenTextProperty::FontOptions),
            2,
            "GTK compares the stored copy by pointer, so an equal set notifies again"
        );
        screen.set_font_options(None).unwrap();
        assert!(screen.get_font_options().is_none());
    });
}

#[test]
fn monitor_properties_follow_the_screen() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().clone();
        let monitor = display.get_monitor(0).unwrap();
        assert!(monitor.is_valid());
        assert_eq!(monitor.get_display(), display.identity());
        let geometry = monitor.get_geometry();
        assert_eq!((geometry.x, geometry.y), (0.0, 0.0));
        assert_eq!(
            (geometry.width, geometry.height),
            (SCREEN_WIDTH, SCREEN_HEIGHT)
        );
        let workarea = monitor.get_workarea();
        assert!(workarea.width <= geometry.width && workarea.height <= geometry.height);
        assert_eq!(monitor.get_scale_factor(), ScaleFactor::new(1, 1).unwrap());
        assert!(monitor.get_refresh_rate() >= 0);
        let _ = (
            monitor.get_manufacturer(),
            monitor.get_model(),
            monitor.is_primary(),
        );
        let _ = monitor.get_subpixel_layout();
        assert!(matches!(
            monitor.property(GdkMonitorProperty::Geometry),
            GdkMonitorValue::Geometry(got) if got == geometry
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::WidthMm),
            GdkMonitorValue::Millimeters(mm) if mm == monitor.get_width_mm()
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::HeightMm),
            GdkMonitorValue::Millimeters(mm) if mm == monitor.get_height_mm()
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::Display),
            GdkMonitorValue::Display(got) if got == display.identity()
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::RefreshRate),
            GdkMonitorValue::RefreshRate(_)
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::Manufacturer),
            GdkMonitorValue::Text(_)
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::Model),
            GdkMonitorValue::Text(_)
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::ScaleFactor),
            GdkMonitorValue::Scale(_)
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::SubpixelLayout),
            GdkMonitorValue::Subpixel(_)
        ));
        assert!(matches!(
            monitor.property(GdkMonitorProperty::Workarea),
            GdkMonitorValue::Geometry(got) if got == workarea
        ));

        display.close();
        assert!(
            !monitor.is_valid(),
            "a closed display invalidates its monitors"
        );
        assert_eq!(
            monitor.get_geometry(),
            geometry,
            "the last observation stays readable"
        );
    });
}

#[test]
fn visuals_report_the_true_color_screen() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let screen = fixture.display().get_default_screen();
        let visuals = screen.visuals();
        let system = visuals.get_system();
        assert_eq!(system.get_screen(), screen.identity());
        assert_eq!(system.get_depth(), SCREEN_DEPTH);
        assert_eq!(system.get_visual_type(), GdkVisualType::TrueColor);
        assert_eq!(system.get_bits_per_rgb(), BITS_PER_RGB);
        assert!(system.get_colormap_size() > 0);
        assert!(matches!(
            system.get_byte_order(),
            GdkByteOrder::LeastSignificantFirst | GdkByteOrder::MostSignificantFirst
        ));
        let red = system.get_red_pixel_details();
        assert_eq!(
            (red.mask, red.shift, red.precision),
            (RED_MASK, RED_SHIFT, COLOR_PRECISION)
        );
        assert_eq!(system.get_green_pixel_details().precision, COLOR_PRECISION);
        assert_eq!(system.get_blue_pixel_details().shift, 0);

        assert!(!visuals.list_visuals().is_empty());
        assert!(visuals.get_best_depth().unwrap() >= SCREEN_DEPTH);
        let direct = visuals
            .list_visuals()
            .iter()
            .any(|visual| visual.get_visual_type() == GdkVisualType::DirectColor);
        let expected = if direct {
            GdkVisualType::DirectColor
        } else {
            GdkVisualType::TrueColor
        };
        assert_eq!(
            visuals.get_best_type().unwrap(),
            expected,
            "GTK ranks DirectColor before TrueColor"
        );
        let best = visuals.get_best().unwrap();
        assert_eq!(best.get_depth(), visuals.get_best_depth().unwrap());
        assert!(visuals.get_best_with_depth(SCREEN_DEPTH).unwrap().is_some());
        assert!(visuals.get_best_with_depth(1).unwrap().is_none());
        assert!(
            visuals
                .get_best_with_type(GdkVisualType::TrueColor)
                .unwrap()
                .is_some()
        );
        assert!(
            visuals
                .get_best_with_both(SCREEN_DEPTH, GdkVisualType::TrueColor)
                .unwrap()
                .is_some()
        );
        assert!(
            visuals
                .get_best_with_both(SCREEN_DEPTH, GdkVisualType::StaticGray)
                .unwrap()
                .is_none()
        );
    });
}

#[test]
fn app_launch_context_fields() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().identity();
        let context = GdkAppLaunchContext::new(&display).unwrap();
        let snapshot = context.snapshot();
        assert_eq!(snapshot.display, display);
        assert!(snapshot.screen.is_none());
        assert_eq!(snapshot.desktop, -1);
        assert_eq!(snapshot.timestamp, GDK_CURRENT_TIME);
        assert!(snapshot.icon.is_none() && snapshot.icon_name.is_none());
        assert_eq!(context.property(GdkAppLaunchProperty::Display), display);
        assert!(
            context
                .set_property(GdkAppLaunchProperty::Display, display.clone())
                .is_err(),
            "display is construct-only"
        );
        assert!(
            GdkAppLaunchContext::new_for_default_display(fixture.manager())
                .unwrap()
                .is_some()
        );

        context.set_display(Some(&display)).unwrap();
        context.set_display(None).unwrap();
        let screen = fixture.display().get_default_screen().identity();
        context.set_screen(Some(&screen)).unwrap();
        context.set_desktop(LAUNCH_DESKTOP);
        context.set_timestamp(LAUNCH_TIME);
        context.set_icon(Some(Rc::new(GdkLaunchIcon::Themed(vec![
            "folder".to_owned(),
        ]))));
        context.set_icon_name(Some("folder")).unwrap();
        let snapshot = context.snapshot();
        assert_eq!(snapshot.screen, Some(screen));
        assert_eq!(snapshot.desktop, LAUNCH_DESKTOP);
        assert_eq!(snapshot.timestamp, LAUNCH_TIME);
        assert!(snapshot.icon.is_some());
        assert_eq!(snapshot.icon_name.as_deref(), Some("folder"));
        context.set_icon(None);
        context.set_icon_name(None).unwrap();
        assert!(context.snapshot().icon.is_none() && context.snapshot().icon_name.is_none());
        assert!(context.launch_display_name().starts_with(display.name()));
    });
}

#[test]
fn cursor_constructors_and_images() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().identity();
        let theme = GdkCursorTheme::default();
        let arrow = GdkCursor::new(&display, GdkCursorType::X_CURSOR, &theme).unwrap();
        assert_eq!(arrow.get_cursor_type(), GdkCursorType::X_CURSOR);
        assert_eq!(arrow.get_display(), &display);
        assert!(matches!(
            arrow.property(GdkCursorProperty::CursorType),
            GdkCursorPropertyValue::CursorType(GdkCursorType::X_CURSOR)
        ));
        assert!(matches!(
            arrow.property(GdkCursorProperty::Display),
            GdkCursorPropertyValue::Display(got) if got == display
        ));
        assert!(
            arrow
                .set_property(
                    GdkCursorProperty::CursorType,
                    GdkCursorPropertyValue::CursorType(GdkCursorType::BLANK)
                )
                .is_err()
        );
        let _ = arrow.get_surface().unwrap();
        let _ = arrow.get_image().unwrap();
        let blank = GdkCursor::new_for_display(&display, GdkCursorType::BLANK, &theme).unwrap();
        assert_eq!(blank.get_cursor_type(), GdkCursorType::BLANK);
        assert!(
            GdkCursorType::from_raw(1).is_err(),
            "odd builtin ids do not exist"
        );

        let named = GdkCursor::new_from_name(&display, "none", &theme).unwrap();
        assert_eq!(named.get_cursor_type(), GdkCursorType::BLANK);

        let pixels = vec![CURSOR_PIXEL; (CURSOR_SIDE * CURSOR_SIDE) as usize];
        let surface = GdkCursorSurface::new(
            CURSOR_SIDE,
            CURSOR_SIDE,
            &pixels,
            CURSOR_HOTSPOT,
            [1.0, 1.0],
        )
        .unwrap();
        assert!(
            GdkCursorSurface::new(
                CURSOR_SIDE,
                CURSOR_SIDE,
                &pixels,
                OUTSIDE_HOTSPOT,
                [1.0, 1.0]
            )
            .is_err(),
            "the hotspot lies inside the image"
        );
        let from_surface = GdkCursor::new_from_surface(&display, surface.clone()).unwrap();
        assert_eq!(from_surface.get_cursor_type(), GdkCursorType::PIXMAP);
        assert_eq!(from_surface.get_surface().unwrap(), Some(surface));
        let image = from_surface
            .get_image()
            .unwrap()
            .expect("pixmap cursors have images");
        assert_eq!(image.hotspot, [1, 2]);
        let from_pixbuf = GdkCursor::new_from_pixels(
            &display,
            CURSOR_SIDE,
            CURSOR_SIDE,
            &pixels,
            [0, 0],
            [None, None],
        )
        .unwrap();
        assert_eq!(from_pixbuf.get_cursor_type(), GdkCursorType::PIXMAP);
        let held = from_pixbuf.ref_cursor();
        assert_eq!(held.get_cursor_type(), GdkCursorType::PIXMAP);
        held.unref();
        assert_eq!(from_pixbuf.get_display(), &display);
    });
}
