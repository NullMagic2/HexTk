//! Module: hex_toolkit.tests.verify_gdk.g01.monitors
//! Purpose: Prove GdkMonitor properties and the display and screen monitor queries, monitor
//! signals and workareas with RandR modes, virtual monitors, a fake window manager and servers
//! without RandR.
//! Created: 2026-11-21
//! Architecture: Xvfb has one RandR output ("screen"); xrandr adds modes and RandR 1.5 monitors
//! over it, and FakeSession::refresh re-reads them as GDK does on RRScreenChangeNotify. Values,
//! signal orders and fallbacks were read from GTK 3.24.52 on the same servers.

use crate::fakes::{
    FakeMonitor, FakeSession, FakeX, FakeXOptions, MODE_640X480, MODE_640X480_MILLIHZ,
    MODE_1024X768, MODE_1024X768_MILLIHZ,
};
use hex_toolkit::gdk_desktop::{
    GdkMonitor, GdkMonitorGeometry, GdkMonitorProperty, GdkMonitorValue, GdkNativeDisplay,
    GdkSubpixelLayout,
};
use hex_toolkit::scaling::ScaleFactor;
use std::cell::RefCell;
use std::rc::Rc;

/// RandR sizes Xvfb's automatic monitor at 96 dpi: 640x480 pixels are 169x127 millimetres.
const AUTO_640X480_MM: (u32, u32) = (169, 127);
const AUTO_1024X768_MM: (u32, u32) = (271, 203);
const LEFT: FakeMonitor = FakeMonitor::new(0, 0, 320, 480, 85, 127);
const RIGHT: FakeMonitor = FakeMonitor::new(320, 0, 320, 480, 86, 128);

type Log = Rc<RefCell<Vec<String>>>;

fn geometry(x: f64, y: f64, width: f64, height: f64) -> GdkMonitorGeometry {
    GdkMonitorGeometry {
        x,
        y,
        width,
        height,
    }
}

fn rect(monitor: &FakeMonitor) -> GdkMonitorGeometry {
    geometry(
        f64::from(monitor.x),
        f64::from(monitor.y),
        f64::from(monitor.width),
        f64::from(monitor.height),
    )
}

fn model(monitor: &GdkMonitor) -> String {
    monitor.get_model().unwrap_or_default()
}

fn by_model(display: &GdkNativeDisplay, name: &str) -> GdkMonitor {
    (0..display.get_n_monitors())
        .filter_map(|index| display.get_monitor(index))
        .find(|monitor| model(monitor) == name)
        .unwrap_or_else(|| panic!("monitor {name} is listed"))
}

fn at_point(display: &GdkNativeDisplay, x: f64, y: f64) -> String {
    display
        .get_monitor_at_point(x, y)
        .map(|monitor| model(&monitor))
        .unwrap_or_default()
}

/// Records display and screen monitor signals with the monitor count seen by each handler.
fn watch(session: &FakeSession) -> Log {
    let seen: Log = Rc::new(RefCell::new(Vec::new()));
    let display = &session.display;
    let (sink, probe) = (seen.clone(), display.clone());
    display.connect_monitor_added(move |monitor| {
        let line = format!("added {} n={}", model(monitor), probe.get_n_monitors());
        sink.borrow_mut().push(line);
    });
    let (sink, probe) = (seen.clone(), display.clone());
    display.connect_monitor_removed(move |monitor| {
        let line = format!("removed {} n={}", model(monitor), probe.get_n_monitors());
        sink.borrow_mut().push(line);
    });
    let screen = display.get_default_screen();
    let sink = seen.clone();
    screen.connect_monitors_changed(move |screen| {
        sink.borrow_mut()
            .push(format!("monitors-changed n={}", screen.get_n_monitors()));
    });
    let sink = seen.clone();
    screen.connect_size_changed(move |screen| {
        sink.borrow_mut().push(format!(
            "size-changed {}x{}",
            screen.get_width(),
            screen.get_height()
        ));
    });
    let sink = seen.clone();
    screen.connect_composited_changed(move |screen| {
        sink.borrow_mut()
            .push(format!("composited-changed {}", screen.is_composited()));
    });
    seen
}

fn watch_monitor(log: &Log, monitor: &GdkMonitor) {
    let tag = model(monitor);
    let (sink, name) = (log.clone(), tag.clone());
    monitor.connect_invalidate(move |monitor| {
        sink.borrow_mut()
            .push(format!("invalidate {name} valid={}", monitor.is_valid()));
    });
    let sink = log.clone();
    monitor.connect_changed(move |snapshot| {
        sink.borrow_mut().push(format!(
            "changed {tag} {}x{}",
            snapshot.geometry.width, snapshot.geometry.height
        ));
    });
}

fn split_screen(fake: &FakeX, session: &FakeSession) {
    fake.set_monitor("*LEFT", LEFT);
    fake.set_monitor("RIGHT", RIGHT);
    session.refresh();
}

#[test]
fn xvfb_has_one_primary_monitor_named_after_its_output() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    assert_eq!(display.get_n_monitors(), 1);
    let monitor = display.get_monitor(0).unwrap();
    assert!(monitor.is_valid());
    assert_eq!(monitor.get_display(), display.identity());
    assert_eq!(monitor.get_geometry(), geometry(0.0, 0.0, 640.0, 480.0));
    assert_eq!(
        monitor.get_workarea(),
        monitor.get_geometry(),
        "no window manager runs"
    );
    assert_eq!(
        (monitor.get_width_mm(), monitor.get_height_mm()),
        AUTO_640X480_MM,
        "the RandR monitor size, not the output's 0x0"
    );
    assert_eq!(monitor.get_model().as_deref(), Some("screen"));
    assert_eq!(monitor.get_manufacturer(), None, "Xvfb provides no EDID");
    assert_eq!(
        monitor.get_refresh_rate(),
        0,
        "Xvfb's initial mode has no dot clock"
    );
    assert_eq!(monitor.get_subpixel_layout(), GdkSubpixelLayout::Unknown);
    assert_eq!(monitor.get_scale_factor(), ScaleFactor::default());
    assert!(
        monitor.is_primary(),
        "the only monitor is primary although none is set"
    );
    assert!(
        display
            .get_primary_monitor()
            .is_some_and(|p| p.native_output() == monitor.native_output())
    );
    assert!(display.get_monitor(1).is_none());

    let screen = display.get_default_screen();
    assert_eq!(screen.get_n_monitors(), 1);
    assert_eq!(screen.get_primary_monitor(), Some(0));
    assert_eq!(screen.get_monitor_geometry(0), Some(monitor.get_geometry()));
    assert_eq!(screen.get_monitor_workarea(0), Some(monitor.get_workarea()));
    assert_eq!(screen.get_monitor_width_mm(0), Some(AUTO_640X480_MM.0));
    assert_eq!(screen.get_monitor_height_mm(0), Some(AUTO_640X480_MM.1));
    assert_eq!(screen.get_monitor_plug_name(0).as_deref(), Some("screen"));
    assert_eq!(
        screen.get_monitor_scale_factor(0),
        Some(ScaleFactor::default())
    );
    for missing in [
        screen.get_monitor_geometry(1),
        screen.get_monitor_workarea(1),
    ] {
        assert!(
            missing.is_none(),
            "an index past the monitors gives nothing"
        );
    }
    assert!(screen.get_monitor_width_mm(1).is_none() && screen.get_monitor_height_mm(1).is_none());
    assert!(
        screen.get_monitor_plug_name(1).is_none() && screen.get_monitor_scale_factor(1).is_none()
    );
    assert!(screen.get_monitor(usize::MAX).is_none());

    assert!(matches!(
        monitor.property(GdkMonitorProperty::Display),
        GdkMonitorValue::Display(owner) if owner == display.identity()
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::Geometry),
        GdkMonitorValue::Geometry(area) if area == geometry(0.0, 0.0, 640.0, 480.0)
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::Workarea),
        GdkMonitorValue::Geometry(area) if area == geometry(0.0, 0.0, 640.0, 480.0)
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::WidthMm),
        GdkMonitorValue::Millimeters(169)
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::HeightMm),
        GdkMonitorValue::Millimeters(127)
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::Model),
        GdkMonitorValue::Text(Some(ref name)) if name == "screen"
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::Manufacturer),
        GdkMonitorValue::Text(None)
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::RefreshRate),
        GdkMonitorValue::RefreshRate(0)
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::ScaleFactor),
        GdkMonitorValue::Scale(scale) if scale == ScaleFactor::default()
    ));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::SubpixelLayout),
        GdkMonitorValue::Subpixel(GdkSubpixelLayout::Unknown)
    ));
}

#[test]
fn a_mode_switch_changes_the_monitor_in_place_and_notifies_once() {
    let fake = FakeX::start(FakeXOptions::screen(1024, 768, 24));
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let monitor = display.get_monitor(0).unwrap();
    assert_eq!(
        (monitor.get_width_mm(), monitor.get_height_mm()),
        AUTO_1024X768_MM
    );
    let seen = watch(&session);
    watch_monitor(&seen, &monitor);
    session.refresh();
    assert!(
        seen.borrow().is_empty(),
        "an unchanged refresh emits nothing"
    );

    fake.switch_mode(&MODE_640X480, true);
    session.refresh();
    assert_eq!(
        *seen.borrow(),
        vec![
            "changed screen 640x480".to_owned(),
            "monitors-changed n=1".to_owned(),
            "size-changed 640x480".to_owned(),
        ]
    );
    let same = display.get_monitor(0).unwrap();
    assert_eq!(
        same.native_output(),
        monitor.native_output(),
        "the monitor keeps its identity"
    );
    assert!(monitor.is_valid());
    assert_eq!(monitor.get_geometry(), geometry(0.0, 0.0, 640.0, 480.0));
    assert_eq!(monitor.get_refresh_rate(), MODE_640X480_MILLIHZ);
    assert_eq!(
        (monitor.get_width_mm(), monitor.get_height_mm()),
        AUTO_640X480_MM
    );
    let screen = display.get_default_screen();
    assert_eq!((screen.get_width(), screen.get_height()), (640.0, 480.0));
    seen.borrow_mut().clear();
    session.refresh();
    assert!(
        seen.borrow().is_empty(),
        "a second identical refresh is silent"
    );
}

#[test]
fn a_smaller_mode_without_a_framebuffer_change_shrinks_the_screen_to_its_monitors() {
    let fake = FakeX::start(FakeXOptions::screen(1024, 768, 24));
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    let seen = watch(&session);
    fake.switch_mode(&MODE_640X480, false);
    session.refresh();
    assert_eq!(
        (screen.get_width(), screen.get_height()),
        (640.0, 480.0),
        "GDK's screen size is the monitors' bounding box, not the 1024x768 root"
    );
    assert!(seen.borrow().contains(&"size-changed 640x480".to_owned()));
}

#[test]
fn virtual_monitors_replace_the_automatic_one_in_gdk_signal_order() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let seen = watch(&session);
    let automatic = display.get_monitor(0).unwrap();
    watch_monitor(&seen, &automatic);
    split_screen(&fake, &session);
    assert_eq!(
        *seen.borrow(),
        vec![
            "added RIGHT n=3".to_owned(),
            "added LEFT n=3".to_owned(),
            "removed screen n=2".to_owned(),
            "invalidate screen valid=false".to_owned(),
            "monitors-changed n=2".to_owned(),
        ],
        "GDK announces from the end of its list, where new monitors joined in server order \
         (primary first); the stale one leaves last and the bounding box keeps its size"
    );
    assert!(!automatic.is_valid());
    assert_eq!(
        automatic.get_geometry(),
        geometry(0.0, 0.0, 640.0, 480.0),
        "an invalidated monitor keeps its last observation"
    );
    let left = by_model(display, "LEFT");
    let right = by_model(display, "RIGHT");
    assert_eq!(left.get_geometry(), rect(&LEFT));
    assert_eq!(right.get_geometry(), rect(&RIGHT));
    assert_eq!((left.get_width_mm(), left.get_height_mm()), (85, 127));
    assert_eq!((right.get_width_mm(), right.get_height_mm()), (86, 128));
    assert!(left.is_primary() && !right.is_primary());
    assert!(
        display
            .get_primary_monitor()
            .is_some_and(|p| model(&p) == "LEFT")
    );
    let screen = display.get_default_screen();
    let primary = screen.get_primary_monitor().unwrap();
    assert_eq!(
        screen.get_monitor_plug_name(primary).as_deref(),
        Some("LEFT")
    );
    assert_eq!(
        left.native_output(),
        right.native_output(),
        "both monitors cover Xvfb's single output"
    );

    seen.borrow_mut().clear();
    watch_monitor(&seen, &right);
    fake.delete_monitor("RIGHT");
    session.refresh();
    let lines = seen.borrow().clone();
    assert_eq!(
        lines,
        vec![
            "removed RIGHT n=1".to_owned(),
            "invalidate RIGHT valid=false".to_owned(),
            "monitors-changed n=1".to_owned(),
            "size-changed 320x480".to_owned(),
        ]
    );
    session.refresh();
    assert_eq!(
        seen.borrow().len(),
        lines.len(),
        "invalidate is delivered once"
    );
}

#[test]
fn monitors_at_points_use_gdk_manhattan_distance_with_exclusive_far_edges() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    split_screen(&fake, &session);
    let display = &session.display;
    assert_eq!(at_point(display, 319.0, 10.0), "LEFT");
    assert_eq!(
        at_point(display, 320.0, 10.0),
        "RIGHT",
        "x 320 lies past LEFT's far edge"
    );
    assert_eq!(at_point(display, -50.0, -50.0), "LEFT");
    assert_eq!(at_point(display, 5000.0, 10.0), "RIGHT");
    assert!(display.get_monitor_at_point(f64::NAN, 0.0).is_none());
    let screen = display.get_default_screen();
    let right = screen.get_monitor_at_point(400.0, 400.0).unwrap();
    assert_eq!(
        screen.get_monitor_plug_name(right).as_deref(),
        Some("RIGHT")
    );

    fake.delete_monitor("LEFT");
    fake.delete_monitor("RIGHT");
    fake.set_monitor("*NEAR", FakeMonitor::new(0, 0, 100, 100, 30, 30));
    fake.set_monitor("DIAGONAL", FakeMonitor::new(62, 131, 100, 100, 30, 30));
    session.refresh();
    assert_eq!(
        at_point(display, 50.0, 119.0),
        "NEAR",
        "20 below NEAR beats 12 right plus 12 below DIAGONAL, although the latter is closer"
    );
}

#[test]
fn the_monitor_at_a_window_is_the_one_it_overlaps_most_or_the_nearest() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    split_screen(&fake, &session);
    let display = &session.display;
    let screen = display.get_default_screen();
    let mostly_right = session.toplevel(300, 100, 100, 50);
    let found = session
        .run(display.get_monitor_at_window(&mostly_right))
        .unwrap()
        .unwrap();
    assert_eq!(model(&found), "RIGHT");
    let index = session
        .run(screen.get_monitor_at_window(&mostly_right))
        .unwrap()
        .unwrap();
    assert_eq!(
        screen.get_monitor_plug_name(index).as_deref(),
        Some("RIGHT")
    );
    let mostly_left = session.toplevel(250, 100, 100, 50);
    let found = session
        .run(display.get_monitor_at_window(&mostly_left))
        .unwrap()
        .unwrap();
    assert_eq!(model(&found), "LEFT");
    let outside = session.toplevel(-400, 100, 100, 50);
    let found = session
        .run(display.get_monitor_at_window(&outside))
        .unwrap()
        .unwrap();
    assert_eq!(
        model(&found),
        "LEFT",
        "a window on no monitor takes the one nearest its centre"
    );

    let other = FakeSession::open(&fake);
    let foreign = other.toplevel(10, 10, 10, 10);
    assert!(
        session
            .run(display.get_monitor_at_window(&foreign))
            .is_err(),
        "a window of another display is refused"
    );
    session.run(mostly_left.destroy()).unwrap();
    assert!(
        session
            .run(display.get_monitor_at_window(&mostly_left))
            .is_err()
    );
}

#[test]
fn the_ewmh_workarea_shrinks_only_the_primary_monitor_and_only_with_a_window_manager() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    session.set_root_words("_NET_WORKAREA", "CARDINAL", &[0, 20, 640, 440]);
    split_screen(&fake, &session);
    let display = &session.display;
    let left = by_model(display, "LEFT");
    assert_eq!(
        left.get_workarea(),
        rect(&LEFT),
        "without a window manager GDK ignores it"
    );

    session.pose_as_window_manager(&["_NET_WORKAREA"]);
    session.refresh();
    let right = by_model(display, "RIGHT");
    assert_eq!(left.get_workarea(), geometry(0.0, 20.0, 320.0, 440.0));
    assert_eq!(
        right.get_workarea(),
        rect(&RIGHT),
        "non-primary monitors keep their geometry"
    );
    let screen = display.get_default_screen();
    let primary = screen.get_primary_monitor().unwrap();
    assert_eq!(
        screen.get_monitor_workarea(primary),
        Some(geometry(0.0, 20.0, 320.0, 440.0))
    );

    session.set_root_words(
        "_NET_WORKAREA",
        "CARDINAL",
        &[0, 0, 640, 480, 600, 0, 40, 40],
    );
    session.set_root_words("_NET_CURRENT_DESKTOP", "CARDINAL", &[1]);
    session.refresh();
    assert_eq!(
        left.get_workarea(),
        rect(&LEFT),
        "a workarea off the primary monitor leaves its geometry"
    );
    session.set_root_words("_NET_CURRENT_DESKTOP", "CARDINAL", &[5]);
    session.refresh();
    assert_eq!(
        left.get_workarea(),
        rect(&LEFT),
        "a desktop past the list gives no workarea"
    );
    session.pose_as_window_manager(&["_NET_ACTIVE_WINDOW"]);
    session.set_root_words("_NET_CURRENT_DESKTOP", "CARDINAL", &[0]);
    session.refresh();
    assert_eq!(
        left.get_workarea(),
        rect(&LEFT),
        "the hint must be in _NET_SUPPORTED"
    );
}

#[test]
fn a_server_without_randr_has_one_whole_screen_monitor() {
    let fake = FakeX::start(FakeXOptions::screen(800, 600, 24).without_extension("RANDR"));
    let session = FakeSession::open(&fake);
    let display = &session.display;
    assert_eq!(display.get_n_monitors(), 1);
    let monitor = display.get_monitor(0).unwrap();
    assert_eq!(monitor.get_geometry(), geometry(0.0, 0.0, 800.0, 600.0));
    let screen = display.get_default_screen();
    assert_eq!(
        (monitor.get_width_mm(), monitor.get_height_mm()),
        (
            u32::from(screen.get_width_mm()),
            u32::from(screen.get_height_mm())
        ),
        "the monitor takes the core screen size"
    );
    assert_eq!(
        (monitor.get_width_mm(), monitor.get_height_mm()),
        (203, 152)
    );
    assert_eq!(monitor.get_model(), None);
    assert_eq!(monitor.get_manufacturer(), None);
    assert_eq!(monitor.get_refresh_rate(), 0);
    assert!(monitor.is_primary());
    assert_eq!(
        screen.get_monitor_plug_name(0),
        None,
        "the whole screen has no plug name"
    );
    assert_eq!(at_point(display, 9000.0, 9000.0), "");
    assert!(display.get_monitor_at_point(9000.0, 9000.0).is_some());
    let seen = watch(&session);
    session.refresh();
    assert!(
        seen.borrow().is_empty(),
        "the fallback monitor is stable across refreshes"
    );
    assert_eq!(
        display.get_monitor(0).unwrap().native_output(),
        monitor.native_output()
    );
}

#[test]
fn monitor_handlers_may_query_and_refresh_the_display_reentrantly() {
    let fake = FakeX::plain();
    let session = Rc::new(FakeSession::open(&fake));
    let display = session.display.clone();
    let seen: Log = Rc::new(RefCell::new(Vec::new()));
    let (sink, probe) = (seen.clone(), display.clone());
    display.connect_monitor_added(move |monitor| {
        let listed: Vec<String> = (0..probe.get_n_monitors())
            .filter_map(|index| probe.get_monitor(index))
            .map(|listed| model(&listed))
            .collect();
        sink.borrow_mut().push(format!(
            "added {} valid={} listed={}",
            model(monitor),
            monitor.is_valid(),
            listed.join(",")
        ));
    });
    let (sink, probe) = (seen.clone(), display.clone());
    display.connect_monitor_removed(move |monitor| {
        let listed = (0..probe.get_n_monitors())
            .filter_map(|index| probe.get_monitor(index))
            .any(|listed| {
                listed.native_output() == monitor.native_output()
                    && model(&listed) == model(monitor)
            });
        sink.borrow_mut().push(format!(
            "removed {} listed={listed} valid={}",
            model(monitor),
            monitor.is_valid()
        ));
    });
    split_screen(&fake, &session);
    assert_eq!(
        *seen.borrow(),
        vec![
            "added RIGHT valid=true listed=screen,LEFT,RIGHT".to_owned(),
            "added LEFT valid=true listed=screen,LEFT,RIGHT".to_owned(),
            "removed screen listed=false valid=false".to_owned(),
        ],
        "handlers see the list GDK has at each step"
    );

    let refreshing = session.clone();
    let left = by_model(&display, "LEFT");
    let nested = Rc::new(RefCell::new(None));
    let result = nested.clone();
    left.connect_invalidate(move |_| {
        let outcome = refreshing.run(
            refreshing
                .display
                .refresh_outputs(hex_toolkit::x11::outputs::X11OutputOptions::default()),
        );
        *result.borrow_mut() = Some(outcome.is_ok());
    });
    fake.delete_monitor("LEFT");
    session
        .refresh_result()
        .expect_err("a refresh started from a handler supersedes this one");
    assert_eq!(*nested.borrow(), Some(true), "the nested refresh completes");
    assert_eq!(display.get_n_monitors(), 1);
    assert_eq!(model(&display.get_monitor(0).unwrap()), "RIGHT");
}

#[test]
fn closing_from_a_monitor_handler_stops_the_refresh_safely() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    let count = Rc::new(RefCell::new(0));
    let (counter, closing) = (count.clone(), display.clone());
    display.connect_monitor_added(move |_| {
        *counter.borrow_mut() += 1;
        closing.close();
    });
    fake.set_monitor("*LEFT", LEFT);
    fake.set_monitor("RIGHT", RIGHT);
    assert!(
        session.refresh_result().is_err(),
        "the closed display ends the refresh"
    );
    assert_eq!(
        *count.borrow(),
        1,
        "no further monitor is announced after close"
    );
    assert!(display.is_closed());
    assert_eq!(display.get_n_monitors(), 0);
}

#[test]
fn each_display_owns_its_monitors() {
    let first = FakeX::plain();
    let second = FakeX::start(FakeXOptions::screen(400, 300, 24));
    let session = FakeSession::open(&first);
    let other = session.open_more(&second.name());
    let mine = session.display.get_monitor(0).unwrap();
    let theirs = other.get_monitor(0).unwrap();
    assert_eq!(mine.get_display(), session.display.identity());
    assert_eq!(theirs.get_display(), other.identity());
    assert_eq!(theirs.get_geometry(), geometry(0.0, 0.0, 400.0, 300.0));
    other.close();
    assert!(!theirs.is_valid() && mine.is_valid());
    assert_eq!(
        theirs.get_display(),
        other.identity(),
        "the owner survives closing"
    );
    assert_eq!(theirs.get_geometry(), geometry(0.0, 0.0, 400.0, 300.0));
    assert_eq!(model(&theirs), "screen");
}

#[test]
fn a_1024x768_mode_reports_its_refresh_rate_and_millimetres() {
    let fake = FakeX::start(FakeXOptions::screen(1280, 1024, 24));
    let session = FakeSession::open(&fake);
    fake.switch_mode(&MODE_1024X768, true);
    session.refresh();
    let monitor = session.display.get_monitor(0).unwrap();
    assert_eq!(monitor.get_geometry(), geometry(0.0, 0.0, 1024.0, 768.0));
    assert_eq!(monitor.get_refresh_rate(), MODE_1024X768_MILLIHZ);
    assert_eq!(
        (monitor.get_width_mm(), monitor.get_height_mm()),
        AUTO_1024X768_MM
    );
    assert!(matches!(
        monitor.property(GdkMonitorProperty::RefreshRate),
        GdkMonitorValue::RefreshRate(MODE_1024X768_MILLIHZ)
    ));
}

#[test]
fn screen_monitor_queries_after_close_are_empty_while_monitors_keep_values() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let screen = display.get_default_screen();
    let monitor = display.get_monitor(0).unwrap();
    let resized = Rc::new(RefCell::new(0));
    let counter = resized.clone();
    screen.connect_size_changed(move |_| *counter.borrow_mut() += 1);
    display.close();
    assert_eq!(display.get_n_monitors(), 0);
    assert!(display.get_monitor(0).is_none());
    assert!(display.get_primary_monitor().is_none());
    assert!(display.get_monitor_at_point(1.0, 1.0).is_none());
    assert_eq!(screen.get_n_monitors(), 0);
    assert_eq!(screen.get_primary_monitor(), None);
    assert_eq!(screen.get_monitor_at_point(1.0, 1.0), None);
    assert!(screen.get_monitor_geometry(0).is_none());
    assert!(screen.get_monitor_workarea(0).is_none());
    assert!(screen.get_monitor_width_mm(0).is_none() && screen.get_monitor_height_mm(0).is_none());
    assert!(screen.get_monitor_plug_name(0).is_none());
    assert!(screen.get_monitor_scale_factor(0).is_none());
    assert_eq!(monitor.get_geometry(), geometry(0.0, 0.0, 640.0, 480.0));
    assert_eq!(
        (monitor.get_width_mm(), monitor.get_height_mm()),
        AUTO_640X480_MM
    );
    assert_eq!(monitor.get_model().as_deref(), Some("screen"));
    assert_eq!(monitor.get_refresh_rate(), 0);
    assert!(monitor.is_primary());
    assert_eq!(monitor.get_scale_factor(), ScaleFactor::default());
    assert_eq!(monitor.get_subpixel_layout(), GdkSubpixelLayout::Unknown);
    assert_eq!(monitor.get_workarea(), monitor.get_geometry());
    assert!(
        session.refresh_result().is_err(),
        "a closed display refreshes nothing"
    );
    assert_eq!(
        *resized.borrow(),
        0,
        "size-changed never follows a closed display"
    );
}
