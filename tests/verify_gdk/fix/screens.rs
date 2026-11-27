//! Module: hex_toolkit.tests.verify_gdk.fix.screens
//! Purpose: Prove the GdkScreen, GdkMonitor and GdkVisual edge cases earlier batches left open:
//! extreme DPI, servers without RandR, second screens, gray visuals, monitors that go away,
//! unset font resolutions and offscreen surfaces a handler supplies wrongly.
//! Created: 2026-11-21
//! Architecture: Each test starts its own FakeX with the configuration it needs. GTK facts from
//! V/probes/gdk-fix-rest/screen_probe.c and misc_a_probe.c (screens) against GTK 3.24.52.

use crate::fakes::{FakeColorClass, FakeMonitor, FakeSession, FakeX, FakeXOptions, MODE_640X480};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_cairo::{GdkRasterContent, GdkRasterSurface};
use hex_toolkit::gdk_desktop::{
    GDK_CURRENT_TIME, GdkByteOrder, GdkFontOptions, GdkMonitorProperty, GdkMonitorValue,
    GdkPangoServices, GdkScreenTextProperty, GdkVisualType,
};
use hex_toolkit::gdk_offscreen::{GdkOffscreenError, GdkOffscreenWindow};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::scaling::ScaleFactor;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Xvfb at -dpi 1000: the core screen is 640x480 pixels over 16x12 millimetres.
const EXTREME_DPI: u32 = 1000;
const EXTREME_SCREEN_MM: (u16, u16) = (16, 12);
/// RandR keeps its output size at the 96 dpi it computed at start: 169x127 millimetres.
const RANDR_OUTPUT_MM: (u32, u32) = (169, 127);
/// Without RandR the whole-screen monitor takes the core size at Xvfb's 100 dpi.
const CORE_MM: (u32, u32) = (163, 122);
const GRAY_DEPTH: u8 = 8;
const BITS_PER_RGB: i32 = 8;

#[test]
fn an_extreme_dpi_gives_core_screen_millimetres_and_randr_monitor_millimetres() {
    let fake = FakeX::start(FakeXOptions::screen(640, 480, 24).dpi(EXTREME_DPI));
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    assert_eq!(
        (screen.get_width_mm(), screen.get_height_mm()),
        EXTREME_SCREEN_MM
    );
    let monitor = session.display.get_monitor(0).unwrap();
    assert_eq!(
        (monitor.get_width_mm(), monitor.get_height_mm()),
        RANDR_OUTPUT_MM
    );
    assert_eq!((screen.get_width(), screen.get_height()), (640.0, 480.0));
}

#[test]
fn without_randr_the_whole_screen_monitor_is_primary_for_display_and_screen() {
    let fake = FakeX::start(FakeXOptions::screen(640, 480, 24).without_extension("RANDR"));
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let screen = display.get_default_screen();
    assert_eq!(screen.get_n_monitors(), 1);
    assert_eq!(screen.get_primary_monitor(), Some(0));
    let primary = display.get_primary_monitor().expect("the fallback monitor");
    let monitor = display.get_monitor(0).unwrap();
    assert_eq!(primary.native_output(), monitor.native_output());
    assert_eq!((monitor.get_width_mm(), monitor.get_height_mm()), CORE_MM);
    assert_eq!(monitor.get_model(), None);
    assert_eq!(monitor.get_scale_factor(), ScaleFactor::default());
    assert_eq!(monitor.get_display(), display.identity());
    // The window at the screen's edge is on it; one of another display is refused.
    let window = session.toplevel(600, 440, 100, 100);
    assert_eq!(
        session.run(screen.get_monitor_at_window(&window)).unwrap(),
        Some(0)
    );
    let other = FakeSession::open(&fake);
    let foreign = other.toplevel(0, 0, 10, 10);
    assert!(session.run(screen.get_monitor_at_window(&foreign)).is_err());
    session.run(window.destroy()).unwrap();
    assert!(session.run(screen.get_monitor_at_window(&window)).is_err());
    let alive = session.toplevel(0, 0, 10, 10);
    display.close();
    assert!(session.run(screen.get_monitor_at_window(&alive)).is_err());
    assert_eq!(screen.get_n_monitors(), 0);
    assert_eq!(screen.get_primary_monitor(), None);
    assert!(display.get_primary_monitor().is_none());
}

#[test]
fn monitors_keep_their_display_through_changes_removal_and_close_without_notifying_it() {
    let fake = FakeX::start(FakeXOptions::screen(1024, 768, 24));
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let monitor = display.get_monitor(0).unwrap();
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    monitor.connect_changed(move |snapshot| sink.borrow_mut().push(snapshot.geometry));
    let identity = display.identity();
    let display_value = || match monitor.property(GdkMonitorProperty::Display) {
        GdkMonitorValue::Display(value) => value,
        _ => panic!("the display property holds a display"),
    };
    // A mode switch changes the monitor once; its display is construct-only and never changes.
    fake.switch_mode(&MODE_640X480, true);
    session.refresh();
    assert_eq!(changes.borrow().len(), 1);
    assert_eq!(display_value(), identity);
    // A virtual monitor replaces the automatic one: the removed one keeps its display and
    // scale.
    fake.set_monitor("left", FakeMonitor::new(0, 0, 320, 480, 80, 120));
    session.refresh();
    assert!(!monitor.is_valid(), "the automatic monitor is replaced");
    assert_eq!(monitor.get_display(), identity);
    assert_eq!(monitor.get_scale_factor(), ScaleFactor::default());
    let virtual_monitor = display.get_monitor(0).unwrap();
    fake.delete_monitor("left");
    session.refresh();
    assert_eq!(virtual_monitor.get_display(), identity);
    let count = changes.borrow().len();
    display.close();
    assert_eq!(
        changes.borrow().len(),
        count,
        "closing emits no monitor change"
    );
    assert_eq!(display_value(), identity);
    assert_eq!(virtual_monitor.get_display(), identity);
}

#[test]
fn a_second_screen_has_its_own_root_name_display_and_compositing_state() {
    let options = FakeXOptions::screen(640, 480, 24).with_screen(400, 300, 16);
    let fake = FakeX::start(options);
    let first = FakeSession::open(&fake);
    let second = FakeSession::open_name(&fake.screen_name(1));
    let named = FakeSession::open_name(&fake.screen_name(0));
    let (zero, one) = (
        first.display.get_default_screen(),
        second.display.get_default_screen(),
    );
    assert_eq!(zero.make_display_name(), fake.screen_name(0));
    assert_eq!(one.make_display_name(), fake.screen_name(1));
    assert_eq!(
        named.display.get_default_screen().make_display_name(),
        fake.screen_name(0)
    );
    assert_ne!(zero.get_root_window(), one.get_root_window());
    assert_eq!(one.get_display(), second.display.identity());
    assert_ne!(one.get_display(), first.display.identity());
    let visuals = one.list_visuals();
    assert!(visuals.iter().any(|visual| visual.get_depth() == 16));
    assert!(
        visuals
            .iter()
            .all(|visual| visual.get_screen() == one.identity())
    );
    // GTK's compositing state is per screen number: _NET_WM_CM_S1 composites screen 1 only.
    let compositor = FakeSession::open(&fake);
    let owner = compositor.toplevel(0, 0, 1, 1);
    compositor
        .run(compositor.display.selection_owner_set(
            compositor.atom("_NET_WM_CM_S1"),
            Some(owner.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    first.refresh();
    second.refresh();
    assert!(!zero.is_composited());
    assert!(one.is_composited());
}

#[test]
fn a_static_gray_server_has_a_gray_system_visual_with_eight_bits_in_lsb_order() {
    let options =
        FakeXOptions::screen(640, 480, GRAY_DEPTH).color_class(FakeColorClass::StaticGray);
    let fake = FakeX::start(options);
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    let system = screen.get_system_visual();
    assert_eq!(system.get_visual_type(), GdkVisualType::StaticGray);
    assert_eq!(system.get_depth(), i32::from(GRAY_DEPTH));
    assert_eq!(system.get_bits_per_rgb(), BITS_PER_RGB);
    assert_eq!(system.get_byte_order(), GdkByteOrder::LeastSignificantFirst);
    assert_eq!(
        screen.visuals().get_system().native_id(),
        system.native_id()
    );
    // screen_probe.c: every visual of the server reports 8 bits per RGB and LSB order.
    let visuals = screen.list_visuals();
    assert!(
        visuals
            .iter()
            .any(|visual| visual.native_id() == system.native_id())
    );
    for visual in visuals {
        assert_eq!(visual.get_bits_per_rgb(), BITS_PER_RGB);
        assert_eq!(visual.get_byte_order(), GdkByteOrder::LeastSignificantFirst);
    }
}

#[test]
fn pango_contexts_copy_an_unset_resolution_and_offscreen_surfaces_refuse_bad_supplies() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    screen.set_resolution(-5.0).unwrap();
    let services = GdkPangoServices::new(&session.manager, None, None);
    let context = services.context_get_for_screen(&screen).unwrap();
    // GTK passes the unset -1 on; Pango then lays out at 96 dpi.
    assert_eq!(context.snapshot().unwrap().resolution, -1.0);
    assert_eq!(
        screen
            .create_text_context()
            .unwrap()
            .effective_dpi()
            .unwrap(),
        96.0
    );
    // Default-valued font options are not "no options". GTK compares the stored copy by
    // pointer, so every set notifies, even with equal options; clearing notifies once.
    screen.set_font_options(None).unwrap();
    let notified = Rc::new(Cell::new(0));
    let count = notified.clone();
    screen.connect_text_notify(move |change| {
        if change.property == GdkScreenTextProperty::FontOptions {
            count.set(count.get() + 1);
        }
    });
    let defaults = Rc::new(GdkFontOptions::default());
    screen.set_font_options(Some(&defaults)).unwrap();
    screen.set_font_options(Some(&defaults)).unwrap();
    assert_eq!(notified.get(), 2);
    assert_eq!(screen.get_font_options().as_deref(), Some(&*defaults));
    screen.set_font_options(None).unwrap();
    screen.set_font_options(None).unwrap();
    assert_eq!((notified.get(), screen.get_font_options()), (3, None));
    // An offscreen surface supplied at the wrong size is refused and not kept; asking again
    // from the handler is refused while the first request runs.
    let display = session.display.identity();
    let size = PixelDimensions::new(8, 6).unwrap();
    let window =
        GdkOffscreenWindow::new_at_root(&display, size, ScaleFactor::default(), RgbProfile::Srgb)
            .unwrap();
    let nested = Rc::new(RefCell::new(None));
    let seen = nested.clone();
    let handler = window.connect_create_surface(move |query| {
        *seen.borrow_mut() = Some(query.window.get_surface().is_err());
        let wrong = PixelDimensions::new(4, 4).unwrap();
        Some(
            GdkRasterSurface::allocate(
                wrong,
                ScaleFactor::default(),
                RgbProfile::Srgb,
                GdkRasterContent::ColorAlpha,
            )
            .unwrap(),
        )
    });
    assert!(matches!(
        window.get_surface(),
        Err(GdkOffscreenError::InvalidSurface)
    ));
    assert_eq!(*nested.borrow(), Some(true));
    assert!(window.disconnect_create_surface(handler));
    assert_eq!(window.get_surface().unwrap().dimensions(), size);
    session.display.close();
    assert!(services.context_get_for_screen(&screen).is_err());
}
