//! Module: hex_toolkit.tests.verify_gdk.g01.screens
//! Purpose: Prove GdkScreen geometry, numbering, root windows, font resolution, settings and the
//! EWMH queries on fake servers with one or two screens, DPI options and X resources.
//! Created: 2026-11-21
//! Architecture: Each test starts a private Xvfb, optionally loads X resources or poses the root
//! window as an EWMH window manager through the session helpers, and opens it with its own
//! manager. Expected values were read from GTK 3.24.52 on the same configurations.

use crate::fakes::{FakeSession, FakeX, FakeXOptions};
use hex_toolkit::gdk_desktop::{
    GdkFontHintStyle, GdkFontOptions, GdkScreenSettingType, GdkScreenSettingValue,
    GdkScreenTextProperty, GdkScreenTextValue,
};
use hex_toolkit::scaling::ScaleFactor;
use std::cell::RefCell;
use std::rc::Rc;

/// Xvfb's default 100 dpi gives a 640x480 screen 163x122 millimetres.
const PLAIN_MILLIMETRES: (u16, u16) = (163, 122);
/// At -dpi 120 the same screen measures 135x102 millimetres.
const DPI120_MILLIMETRES: (u16, u16) = (135, 102);
/// gtk-xft-dpi is 1024 times the dots per inch.
const XFT_DPI_UNIT: i32 = 1024;
const DEFAULT_DPI: f64 = 96.0;
const RESOURCE_DPI: f64 = 120.0;
const EXPLICIT_DPI: f64 = 150.0;

fn xwininfo_root(fake: &FakeX, screen: usize) -> u32 {
    let output = fake.tool_ok(
        "xwininfo",
        &["-root", "-display", &fake.screen_name(screen)],
    );
    let start = output
        .find("Window id: 0x")
        .expect("xwininfo prints the root id")
        + 13;
    let hex: String = output[start..]
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .collect();
    u32::from_str_radix(&hex, 16).expect("hexadecimal window id")
}

#[test]
fn the_default_screen_reports_its_root_size_millimetres_number_and_name() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let screen = display.get_default_screen();
    assert_eq!(screen.get_number(), 0);
    assert_eq!(screen.make_display_name(), fake.screen_name(0));
    assert_eq!(screen.get_display(), display.identity());
    assert_eq!((screen.get_width(), screen.get_height()), (640.0, 480.0));
    assert_eq!(
        (screen.get_width_mm(), screen.get_height_mm()),
        PLAIN_MILLIMETRES
    );
    assert_eq!(screen.get_root_window().id(), xwininfo_root(&fake, 0));
    assert_eq!(screen.get_root_scale_factor(), ScaleFactor::default());
    assert!(
        display
            .get_screen(0)
            .is_some_and(|first| first.identity() == screen.identity())
    );
    let manager = &session.manager;
    assert_eq!(manager.screen_width().unwrap(), 640.0);
    assert_eq!(manager.screen_height().unwrap(), 480.0);
    assert_eq!(manager.screen_width_mm().unwrap(), PLAIN_MILLIMETRES.0);
    assert_eq!(manager.screen_height_mm().unwrap(), PLAIN_MILLIMETRES.1);
    assert_eq!(
        manager.get_default_root_window().unwrap(),
        screen.get_root_window()
    );
    assert!(
        manager
            .get_default_screen()
            .is_some_and(|s| s.identity() == screen.identity())
    );

    display.close();
    assert_eq!(
        screen.get_width(),
        640.0,
        "a screen keeps its last geometry"
    );
    assert_eq!(screen.get_number(), 0);
    assert_eq!(screen.make_display_name(), fake.screen_name(0));
    assert_eq!(screen.get_root_window().id(), xwininfo_root(&fake, 0));
    assert_eq!(screen.get_display(), display.identity());
    assert_eq!(
        display.get_n_screens(),
        1,
        "a closed display keeps its screens"
    );
    assert!(
        display
            .get_screen(0)
            .is_some_and(|first| first.identity() == screen.identity())
    );
    assert!(display.get_default_seat().is_none() && display.list_seats().is_empty());
    assert!(display.list_devices().is_empty());
    assert!(manager.get_default_screen().is_none());
    assert!(manager.screen_width().is_err() && manager.screen_height_mm().is_err());
    assert!(manager.get_default_root_window().is_err());
}

#[test]
fn a_dpi_option_changes_screen_millimetres_only() {
    let fake = FakeX::start(FakeXOptions::screen(640, 480, 24).dpi(120));
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    assert_eq!(
        (screen.get_width_mm(), screen.get_height_mm()),
        DPI120_MILLIMETRES
    );
    assert_eq!((screen.get_width(), screen.get_height()), (640.0, 480.0));
    assert_eq!(
        screen.get_resolution(),
        DEFAULT_DPI,
        "the font resolution comes from Xft.dpi, not from the server size"
    );
}

#[test]
fn a_display_name_with_a_screen_suffix_selects_that_screen() {
    let options = FakeXOptions::screen(640, 480, 24).with_screen(400, 300, 16);
    let fake = FakeX::start(options);
    let second = FakeSession::open_name(&fake.screen_name(1));
    let screen = second.display.get_default_screen();
    assert_eq!(screen.get_number(), 1);
    assert_eq!(screen.make_display_name(), fake.screen_name(1));
    assert_eq!((screen.get_width(), screen.get_height()), (400.0, 300.0));
    assert_eq!(screen.get_system_visual().get_depth(), 16);
    assert_eq!(screen.get_root_window().id(), xwininfo_root(&fake, 1));
    assert_eq!(second.display.get_name(), fake.screen_name(1));
    assert_eq!(second.manager.query_depths().unwrap(), vec![32, 16]);

    let first = FakeSession::open(&fake);
    let screen = first.display.get_default_screen();
    assert_eq!(screen.get_number(), 0);
    assert_eq!((screen.get_width(), screen.get_height()), (640.0, 480.0));
    assert_eq!(screen.get_root_window().id(), xwininfo_root(&fake, 0));
}

#[test]
fn a_two_screen_server_exposes_only_the_default_screen_as_gtk() {
    let options = FakeXOptions::screen(640, 480, 24).with_screen(400, 300, 16);
    let fake = FakeX::start(options);
    let session = FakeSession::open_name(&fake.screen_name(1));
    assert_eq!(session.display.get_n_screens(), 1);
    assert!(session.display.get_screen(1).is_none());
    assert_eq!(session.display.get_screen(0).unwrap().get_number(), 1);
    assert_eq!(session.display.get_n_monitors(), 1);
    // V/probes/gdk-fix-rest/misc_a_probe.c screens: the default screen's size, name and monitor.
    let screen = session.display.get_default_screen();
    assert_eq!(screen.get_width(), 400.0);
    assert_eq!(screen.make_display_name(), fake.screen_name(1));
    let monitor = session.display.get_monitor(0).unwrap();
    assert_eq!(
        (monitor.get_geometry().width, monitor.get_geometry().height),
        (400.0, 300.0)
    );
    assert!(session.display.get_primary_monitor().is_some());
    let first = FakeSession::open(&fake);
    assert_eq!(first.display.get_n_screens(), 1);
    assert_eq!(first.display.get_default_screen().get_number(), 0);
    assert!(first.display.get_screen(1).is_none());
    assert_eq!(first.display.get_n_monitors(), 1);
    let monitor = first.display.get_monitor(0).unwrap();
    assert_eq!(monitor.get_geometry().width, 640.0);
}

#[test]
fn the_font_resolution_follows_xft_dpi_until_set_explicitly() {
    let fake = FakeX::plain();
    fake.load_resources("Xft.dpi: 120\n");
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    assert_eq!(screen.get_resolution(), RESOURCE_DPI);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    screen.connect_text_notify(move |change| {
        sink.borrow_mut()
            .push((change.property, change.snapshot.resolution));
    });
    screen.set_resolution(RESOURCE_DPI).unwrap();
    assert!(
        changes.borrow().is_empty(),
        "an unchanged resolution does not notify"
    );
    screen.set_resolution(EXPLICIT_DPI).unwrap();
    assert_eq!(
        *changes.borrow(),
        vec![(GdkScreenTextProperty::Resolution, EXPLICIT_DPI)]
    );
    screen.set_resolution(-7.0).unwrap();
    assert_eq!(
        screen.get_resolution(),
        -1.0,
        "negative values reset to the unset -1"
    );
    screen.set_resolution(-2.0).unwrap();
    assert_eq!(
        changes.borrow().len(),
        2,
        "-2 normalizes to the stored -1 and does not notify"
    );
    assert!(matches!(
        screen.text_property(GdkScreenTextProperty::Resolution),
        GdkScreenTextValue::Resolution(value) if value == -1.0
    ));
    let snapshot = screen.create_text_context().unwrap();
    assert_eq!(
        snapshot.effective_dpi().unwrap(),
        DEFAULT_DPI,
        "unset means 96 dpi for text"
    );

    session.display.close();
    assert!(
        screen.create_text_context().is_err(),
        "a closed display creates no text context"
    );
    screen.set_resolution(EXPLICIT_DPI).unwrap();
    assert_eq!(
        screen.get_resolution(),
        EXPLICIT_DPI,
        "the property still stores values"
    );
}

#[test]
fn font_options_are_copied_and_notify_per_set_until_the_screen_closes() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    let notified = Rc::new(RefCell::new(0));
    let sink = notified.clone();
    screen.connect_text_notify(move |change| {
        if change.property == GdkScreenTextProperty::FontOptions {
            *sink.borrow_mut() += 1;
        }
    });
    let options = Rc::new(GdkFontOptions {
        hint_style: GdkFontHintStyle::Slight,
        ..GdkFontOptions::default()
    });
    screen.set_font_options(Some(&options)).unwrap();
    let stored = screen.get_font_options().unwrap();
    assert_eq!(*stored, *options);
    assert!(
        !Rc::ptr_eq(&stored, &options),
        "the screen keeps its own copy"
    );
    screen.set_font_options(None).unwrap();
    screen.set_font_options(None).unwrap();
    assert_eq!(*notified.borrow(), 2, "clearing twice notifies once");
    assert!(screen.get_font_options().is_none());
    session.display.close();
    screen.set_font_options(Some(&options)).unwrap();
    assert_eq!(*notified.borrow(), 3);
    assert!(screen.create_text_context().is_err());
}

#[test]
fn settings_without_xsettings_fall_back_to_xft_resources_only() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    let dpi = session.run(screen.get_setting("gtk-xft-dpi")).unwrap();
    assert_eq!(
        dpi,
        Some(GdkScreenSettingValue::Integer(96 * XFT_DPI_UNIT)),
        "Xft defaults answer gtk-xft-dpi as GTK does"
    );
    assert_eq!(
        session
            .run(screen.get_setting("gtk-double-click-time"))
            .unwrap(),
        None,
        "no XSETTINGS manager runs"
    );
    assert_eq!(
        session
            .run(screen.get_setting("gtk-no-such-setting"))
            .unwrap(),
        None
    );
    assert_eq!(session.run(screen.get_setting("")).unwrap(), None);
    assert_eq!(
        session
            .run(session.manager.setting_get("gtk-xft-dpi"))
            .unwrap(),
        Some(GdkScreenSettingValue::Integer(96 * XFT_DPI_UNIT))
    );
    assert_eq!(
        session
            .run(screen.get_setting_as("gtk-xft-dpi", GdkScreenSettingType::Integer))
            .unwrap(),
        Some(GdkScreenSettingValue::Integer(96 * XFT_DPI_UNIT))
    );
    session.display.close();
    assert!(session.run(screen.get_setting("gtk-xft-dpi")).is_err());
    assert_eq!(
        session
            .run(session.manager.setting_get("gtk-xft-dpi"))
            .unwrap(),
        None,
        "without a default display gdk_setting_get answers FALSE"
    );
}

#[test]
fn xft_resources_feed_the_setting_values() {
    let fake = FakeX::plain();
    fake.load_resources("Xft.dpi: 120\nXft.antialias: 0\nXft.hintstyle: hintfull\n");
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    assert_eq!(
        session.run(screen.get_setting("gtk-xft-dpi")).unwrap(),
        Some(GdkScreenSettingValue::Integer(120 * XFT_DPI_UNIT))
    );
    assert_eq!(
        session
            .run(screen.get_setting("gtk-xft-antialias"))
            .unwrap(),
        Some(GdkScreenSettingValue::Integer(0))
    );
    assert_eq!(
        session
            .run(screen.get_setting("gtk-xft-hintstyle"))
            .unwrap(),
        Some(GdkScreenSettingValue::Text("hintfull".to_owned()))
    );
}

#[test]
fn ewmh_window_queries_need_a_window_manager_that_supports_them() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    let root = screen.get_root_window().id();
    session.set_root_words("_NET_ACTIVE_WINDOW", "WINDOW", &[root]);
    session.set_root_words("_NET_CLIENT_LIST_STACKING", "WINDOW", &[root, root]);
    assert_eq!(
        session.run(screen.get_active_window()).unwrap(),
        None,
        "without _NET_SUPPORTING_WM_CHECK GDK ignores the root properties"
    );
    assert!(session.run(screen.get_window_stack()).unwrap().is_empty());

    session.pose_as_window_manager(&["_NET_ACTIVE_WINDOW"]);
    assert_eq!(session.run(screen.get_active_window()).unwrap(), Some(root));
    assert!(
        session.run(screen.get_window_stack()).unwrap().is_empty(),
        "the stack needs _NET_CLIENT_LIST_STACKING in _NET_SUPPORTED"
    );
    session.pose_as_window_manager(&["_NET_ACTIVE_WINDOW", "_NET_CLIENT_LIST_STACKING"]);
    assert_eq!(
        session.run(screen.get_window_stack()).unwrap(),
        vec![root, root]
    );
    session.set_root_words("_NET_ACTIVE_WINDOW", "WINDOW", &[0]);
    assert_eq!(
        session.run(screen.get_active_window()).unwrap(),
        None,
        "a None active window reads as none"
    );
    session.display.close();
    assert!(session.run(screen.get_active_window()).is_err());
    assert!(session.run(screen.get_window_stack()).is_err());
}

#[test]
fn toplevel_windows_list_the_application_windows_of_the_screen() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    assert!(
        session
            .run(screen.get_toplevel_windows())
            .unwrap()
            .is_empty()
    );
    let first = session.toplevel(10, 10, 50, 40);
    let second = session.toplevel(100, 10, 50, 40);
    let listed: Vec<u32> = session
        .run(screen.get_toplevel_windows())
        .unwrap()
        .iter()
        .map(|window| window.native_window().id())
        .collect();
    assert_eq!(listed.len(), 2);
    for window in [&first, &second] {
        assert!(listed.contains(&window.native_window().id()));
    }
    session.run(first.destroy()).unwrap();
    let listed = session.run(screen.get_toplevel_windows()).unwrap();
    assert_eq!(listed.len(), 1, "a destroyed toplevel leaves the list");
    session.display.close();
    assert!(session.run(screen.get_toplevel_windows()).is_err());
}

#[test]
fn a_xinerama_server_with_a_fake_frame_rate_still_has_one_screen() {
    let options = FakeXOptions::screen(640, 480, 24)
        .with_screen(400, 300, 24)
        .xinerama(true)
        .fake_screen_fps(30);
    let mut fake = FakeX::start(options);
    assert!(fake.is_running());
    let session = FakeSession::open(&fake);
    assert_eq!(session.display.get_name(), format!(":{}", fake.number()));
    assert_eq!(
        session.display.get_n_screens(),
        1,
        "Xvfb merges Xinerama screens into one"
    );
    let screen = session.display.get_default_screen();
    assert_eq!((screen.get_width(), screen.get_height()), (640.0, 480.0));
    assert_eq!(session.display.get_n_monitors(), 1);
}

#[test]
fn root_properties_set_by_other_clients_are_read_back() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    session.pose_as_window_manager(&["_NET_WORKAREA"]);
    fake.set_root_property("_NET_WORKAREA", "32c", "0, 25, 640, 455");
    assert!(
        fake.root_property("_NET_WORKAREA")
            .contains("0, 25, 640, 455")
    );
    session.refresh();
    let monitor = session.display.get_monitor(0).unwrap();
    assert_eq!(
        monitor.get_workarea().y,
        25.0,
        "xprop's CARDINAL workarea applies"
    );
    assert_eq!(monitor.get_workarea().height, 455.0);
    fake.remove_root_property("_NET_WORKAREA");
    session.refresh();
    assert_eq!(
        monitor.get_workarea(),
        monitor.get_geometry(),
        "no property, no workarea"
    );
}
