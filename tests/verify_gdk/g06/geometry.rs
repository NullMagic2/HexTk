//! Module: hex_toolkit.tests.verify_gdk.g06.geometry
//! Purpose: Prove window geometry on a fake server without a window manager: positions, sizes,
//! origins and root coordinates, parent coordinate translation, moving and resizing, size
//! constraints, WM_NORMAL_HINTS, and the screen, visual, display and scale of a window.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession. GTK facts from
//! V/probes/g06/win_probe.c, native_probe.c and place_probe.c (GTK 3.24.52): sizes below one
//! become one, a child's root origin is its toplevel's, coordinates keep their fractions, and
//! gdk_window_constrain_size clamps, floors to increments and fixes the aspect without the base.

use crate::fakes::{FakeScreen, FakeSession, FakeX, FakeXOptions};
use crate::gdk_g02_support::shown_toplevel;
use crate::gdk_g06_support::{child, shown_child, xprop};
use hex_toolkit::gdk_window::{GdkGeometryHints, GdkGravity, GdkWindowError};
use hex_toolkit::scaling::ScaleFactor;

const X: i32 = 30;
const Y: i32 = 40;
const WIDTH: i32 = 50;
const HEIGHT: i32 = 40;

fn server_geometry(fake: &FakeX, window: &hex_toolkit::GdkWindow) -> (i32, i32, i32, i32) {
    let id = format!("{:#x}", window.native_window().id());
    let info = fake.tool_ok("xwininfo", &["-id", &id]);
    let field = |name: &str| -> i32 {
        info.lines()
            .find_map(|line| line.trim().strip_prefix(name))
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or_else(|| panic!("xwininfo {name} in {info}"))
    };
    (
        field("Relative upper-left X:"),
        field("Relative upper-left Y:"),
        field("Width:"),
        field("Height:"),
    )
}

#[test]
fn toplevel_positions_sizes_and_origins_follow_the_server() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(X, Y, WIDTH, HEIGHT);
    // Before the map the server already holds the requested geometry.
    let geometry = session.run(window.get_geometry()).unwrap();
    assert_eq!(
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (30.0, 40.0, 50.0, 40.0)
    );
    assert_eq!(session.run(window.get_position()).unwrap(), (30.0, 40.0));
    assert_eq!(session.run(window.get_width()).unwrap(), 50.0);
    assert_eq!(session.run(window.get_height()).unwrap(), 40.0);
    session.run(window.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    let origin = session.run(window.get_origin()).unwrap();
    assert_eq!((origin.x, origin.y), (30.0, 40.0));
    assert!(origin.same_screen);
    let root = session.run(window.get_root_coords(3.0, 4.0)).unwrap();
    assert_eq!((root.x, root.y), (33.0, 44.0));
    // Without a window manager the root origin is the window's own position.
    assert_eq!(session.run(window.get_root_origin()).unwrap(), (30.0, 40.0));
    // Off-screen positions are reported as they are.
    session.run(window.move_window(-20.0, -10.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(session.run(window.get_position()).unwrap(), (-20.0, -10.0));
    let origin = session.run(window.get_origin()).unwrap();
    assert_eq!((origin.x, origin.y), (-20.0, -10.0));
    let root = session.run(window.get_root_coords(-5.0, 2.0)).unwrap();
    assert_eq!((root.x, root.y), (-25.0, -8.0));
    assert_eq!(
        session.run(window.get_root_origin()).unwrap(),
        (-20.0, -10.0)
    );
    // Hidden again, the answers stay; destroyed, every query refuses.
    session.run(window.hide()).unwrap();
    assert_eq!(session.run(window.get_width()).unwrap(), 50.0);
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        session.run(window.get_geometry()),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(window.get_position()).is_err());
    assert!(session.run(window.get_width()).is_err());
    assert!(session.run(window.get_height()).is_err());
    assert!(session.run(window.get_origin()).is_err());
    assert!(session.run(window.get_root_coords(1.0, 1.0)).is_err());
    assert!(session.run(window.get_root_origin()).is_err());
}

#[test]
fn child_coordinates_translate_through_the_parent_with_fractions() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_toplevel(&session, X, Y, WIDTH, HEIGHT);
    let inner = shown_child(&session, &toplevel, (5, 6, 20, 10));
    let geometry = session.run(inner.get_geometry()).unwrap();
    assert_eq!(
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (5.0, 6.0, 20.0, 10.0)
    );
    assert_eq!(session.run(inner.get_position()).unwrap(), (5.0, 6.0));
    let origin = session.run(inner.get_origin()).unwrap();
    assert_eq!((origin.x, origin.y), (35.0, 46.0));
    let root = session.run(inner.get_root_coords(2.0, 3.0)).unwrap();
    assert_eq!((root.x, root.y), (37.0, 49.0));
    // A child's root origin is its toplevel's (GTK: 30,40 for a child at 5,6).
    assert_eq!(session.run(inner.get_root_origin()).unwrap(), (30.0, 40.0));
    assert_eq!(
        session.run(inner.coords_to_parent(1.5, 2.0)).unwrap(),
        (6.5, 8.0)
    );
    assert_eq!(
        session.run(inner.coords_from_parent(1.5, 2.0)).unwrap(),
        (-3.5, -4.0)
    );
    // A round trip returns the point; a toplevel's parent is the root.
    let (x, y) = session.run(inner.coords_to_parent(-7.25, 100.0)).unwrap();
    assert_eq!(
        session.run(inner.coords_from_parent(x, y)).unwrap(),
        (-7.25, 100.0)
    );
    assert_eq!(
        session.run(toplevel.coords_to_parent(1.0, 1.0)).unwrap(),
        (31.0, 41.0)
    );
    assert_eq!(
        session
            .run(toplevel.coords_from_parent(31.0, 41.0))
            .unwrap(),
        (1.0, 1.0)
    );
    // Moving the child changes every answer at once.
    session.run(inner.move_window(10.0, 1.0)).unwrap();
    assert_eq!(
        session.run(inner.coords_to_parent(0.0, 0.0)).unwrap(),
        (10.0, 1.0)
    );
    // Non-finite coordinates refuse; destroyed windows refuse.
    assert!(matches!(
        session.run(inner.coords_to_parent(f64::NAN, 0.0)),
        Err(GdkWindowError::CoordinateRange)
    ));
    assert!(matches!(
        session.run(inner.coords_from_parent(0.0, f64::INFINITY)),
        Err(GdkWindowError::CoordinateRange)
    ));
    session.run(inner.destroy()).unwrap();
    assert!(session.run(inner.coords_to_parent(1.0, 1.0)).is_err());
    assert!(session.run(inner.coords_from_parent(1.0, 1.0)).is_err());
    assert!(session.run(inner.get_root_origin()).is_err());
}

#[test]
fn move_resize_and_move_resize_reach_the_server() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(X, Y, WIDTH, HEIGHT);
    session.run(window.move_window(12.0, 14.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(server_geometry(&fake, &window), (12, 14, 50, 40));
    session.run(window.resize(70.0, 25.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(server_geometry(&fake, &window), (12, 14, 70, 25));
    session
        .run(window.move_resize(3.0, 4.0, 33.0, 22.0))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(server_geometry(&fake, &window), (3, 4, 33, 22));
    // Mapped windows move the same way.
    session.run(window.show()).unwrap();
    session.run(window.move_resize(5.0, 6.0, 7.0, 8.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(server_geometry(&fake, &window), (5, 6, 7, 8));
    // GTK clamps sizes below one to one (resize(0, -3) gives 1x1 on the server).
    session.run(window.resize(0.0, -3.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(server_geometry(&fake, &window), (5, 6, 1, 1));
    session
        .run(window.move_resize(-4.0, -5.0, -1.0, 9.0))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(server_geometry(&fake, &window), (-4, -5, 1, 9));
    // Children move inside their parent.
    let inner = child(&session, &window, (1, 1, 4, 4));
    session.run(inner.move_resize(2.0, 3.0, 5.0, 6.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(server_geometry(&fake, &inner), (2, 3, 5, 6));
    // Coordinates outside the X11 range and non-finite sizes refuse without a request.
    assert!(matches!(
        session.run(window.move_window(1.0e6, 0.0)),
        Err(GdkWindowError::CoordinateRange)
    ));
    assert!(matches!(
        session.run(window.resize(f64::NAN, 4.0)),
        Err(GdkWindowError::CoordinateRange)
    ));
    assert_eq!(server_geometry(&fake, &window), (-4, -5, 1, 9));
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        session.run(window.move_window(1.0, 1.0)),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(window.resize(5.0, 5.0)).is_err());
    assert!(session.run(window.move_resize(1.0, 1.0, 5.0, 5.0)).is_err());
}

fn hints() -> GdkGeometryHints {
    GdkGeometryHints::default()
}

#[test]
fn constrain_size_clamps_floors_to_increments_and_fixes_the_aspect_like_gtk() {
    // Values and results from native_probe.c against GTK 3.24.52.
    let full = |minimum, maximum, base, increments| GdkGeometryHints {
        minimum,
        maximum,
        base,
        increments,
        ..hints()
    };
    let min = Some((10, 20));
    let max = Some((100, 80));
    let base = Some((4, 6));
    let inc = Some((5, 7));
    let cases: [(GdkGeometryHints, (i32, i32), (i32, i32)); 5] = [
        (full(min, max, None, None), (5, 500), (10, 80)),
        (full(min, None, None, inc), (33, 40), (30, 34)),
        (full(None, None, base, inc), (33, 40), (29, 34)),
        (full(min, None, base, inc), (2, 40), (9, 34)),
        (hints(), (-5, 7), (0, 7)),
    ];
    for (hints, (width, height), expected) in cases {
        assert_eq!(
            hints.constrain_size(width, height).unwrap(),
            expected,
            "{hints:?} {width}x{height}"
        );
    }
    let aspect = Some((1.0, 2.0));
    let with_aspect = |minimum, base, increments| GdkGeometryHints {
        aspect,
        ..full(minimum, None, base, increments)
    };
    assert_eq!(
        with_aspect(None, None, None)
            .constrain_size(30, 90)
            .unwrap(),
        (30, 30)
    );
    assert_eq!(
        with_aspect(None, None, None)
            .constrain_size(90, 30)
            .unwrap(),
        (60, 30)
    );
    // GTK 3.24.52 applies the aspect to the full size, base included.
    assert_eq!(
        with_aspect(None, base, None)
            .constrain_size(30, 90)
            .unwrap(),
        (30, 30)
    );
    assert_eq!(
        with_aspect(min, None, inc).constrain_size(30, 90).unwrap(),
        (30, 34)
    );
    // A non-positive aspect bound is ignored, and an inverted range clamps to the maximum.
    let ignored = GdkGeometryHints {
        aspect: Some((0.0, 2.0)),
        ..hints()
    };
    assert_eq!(ignored.constrain_size(30, 90).unwrap(), (30, 90));
    let inverted = full(Some((50, 0)), Some((20, 100)), None, None);
    assert_eq!(inverted.constrain_size(30, 30).unwrap(), (20, 30));
    // The function is pure: the same hints answer the same way again.
    assert_eq!(inverted.constrain_size(30, 30).unwrap(), (20, 30));
}

#[test]
fn geometry_hints_publish_wm_normal_hints_and_replace_earlier_ones() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(100, 100, 200, 100);
    let normal_hints = |window| xprop(&fake, window, "WM_NORMAL_HINTS");
    session
        .run(window.set_geometry_hints(GdkGeometryHints {
            minimum: Some((10, 20)),
            maximum: Some((300, 200)),
            ..hints()
        }))
        .unwrap();
    let text = normal_hints(&window);
    assert!(
        text.contains("program specified minimum size: 10 by 20"),
        "{text}"
    );
    assert!(
        text.contains("program specified maximum size: 300 by 200"),
        "{text}"
    );
    // A second call replaces the hints instead of merging them.
    session
        .run(window.set_geometry_hints(GdkGeometryHints {
            base: Some((4, 6)),
            increments: Some((5, 3)),
            ..hints()
        }))
        .unwrap();
    let text = normal_hints(&window);
    assert!(!text.contains("minimum size"), "{text}");
    assert!(
        text.contains("program specified resize increment: 5 by 3"),
        "{text}"
    );
    assert!(
        text.contains("program specified base size: 4 by 6"),
        "{text}"
    );
    session
        .run(window.set_geometry_hints(GdkGeometryHints {
            aspect: Some((0.5, 2.0)),
            gravity: Some(GdkGravity::SouthEast),
            user_position: true,
            user_size: true,
            program_position: true,
            ..hints()
        }))
        .unwrap();
    let text = normal_hints(&window);
    assert!(text.contains("user specified location"), "{text}");
    assert!(text.contains("program specified location"), "{text}");
    assert!(text.contains("user specified size"), "{text}");
    assert!(
        text.contains("program specified minimum aspect ratio: 32768/65536"),
        "{text}"
    );
    assert!(
        text.contains("program specified maximum aspect ratio: 65536/32768"),
        "{text}"
    );
    assert!(text.contains("window gravity: SouthEast"), "{text}");
    // An empty set clears every hint.
    session.run(window.set_geometry_hints(hints())).unwrap();
    let text = normal_hints(&window);
    assert!(!text.contains("specified"), "{text}");
    assert!(!text.contains("gravity"), "{text}");
    // Hints of a mapped window change in place; destroyed windows refuse.
    session.run(window.show()).unwrap();
    session
        .run(window.set_geometry_hints(GdkGeometryHints {
            maximum: Some((60, 70)),
            ..hints()
        }))
        .unwrap();
    assert!(normal_hints(&window).contains("maximum size: 60 by 70"));
    session.run(window.destroy()).unwrap();
    assert!(
        session
            .run(window.set_geometry_hints(GdkGeometryHints {
                maximum: Some((60, 70)),
                ..hints()
            }))
            .is_err()
    );
}

#[test]
fn screen_visual_display_and_scale_belong_to_the_window() {
    let options = FakeXOptions::default().with_screen(320, 200, 24);
    let fake = FakeX::start(options);
    let session = FakeSession::open(&fake);
    assert_eq!(fake.options().screens.len(), 2);
    assert_eq!(fake.options().screens[1], FakeScreen::new(320, 200, 24));
    let window = session.toplevel(0, 0, WIDTH, HEIGHT);
    assert_eq!(window.get_scale_factor(), ScaleFactor::default());
    assert_eq!(window.get_display(), session.display.identity());
    let default_screen = session.display.get_default_screen();
    let screen = session.run(window.get_screen()).unwrap();
    assert_eq!(screen.root, default_screen.get_root_window().id());
    let visual = session.run(window.get_visual()).unwrap();
    assert_eq!(visual.id, screen.visual.id, "the root visual by default");
    assert_eq!(visual.depth, 24);
    // GTK 3.24 exposes only the default screen (V/probes/gdk-fix-rest/misc_a_probe.c screens):
    // the second screen is reached by opening its display name, and its windows report it.
    assert!(session.display.get_screen(1).is_none());
    let on_second = FakeSession::open_name(&fake.screen_name(1));
    let second = on_second.display.get_default_screen();
    assert_eq!(second.get_number(), 1);
    let windows = crate::gdk_g06_support::windows(&on_second);
    let attributes = hex_toolkit::gdk_window::GdkWindowAttr {
        width: 10,
        height: 10,
        ..Default::default()
    };
    let other = on_second
        .run(hex_toolkit::GdkWindow::new(
            &windows,
            Some(&hex_toolkit::gdk_window::GdkWindowParent::Root(
                second.clone(),
            )),
            &attributes,
        ))
        .unwrap();
    let other_screen = on_second.run(other.get_screen()).unwrap();
    assert_eq!(other_screen.root, second.get_root_window().id());
    assert_eq!((other_screen.width, other_screen.height), (320, 200));
    let inner = child(&on_second, &other, (0, 0, 2, 2));
    assert_eq!(
        on_second.run(inner.get_screen()).unwrap().root,
        second.get_root_window().id()
    );
    // The non-default screen's window: its root visual, its display and scale.
    let other_visual = on_second.run(other.get_visual()).unwrap();
    assert_eq!(other_visual.id, other_screen.visual.id);
    assert_eq!(other.get_display(), on_second.display.identity());
    assert_eq!(other.get_scale_factor(), ScaleFactor::default());
    // A window of a second display on the same server belongs to that display.
    let more = FakeSession::open(&fake);
    let elsewhere = more.toplevel(0, 0, 5, 5);
    assert_eq!(elsewhere.get_display(), more.display.identity());
    assert_ne!(elsewhere.get_display(), session.display.identity());
    assert_eq!(
        more.run(elsewhere.get_screen()).unwrap().root,
        default_screen.get_root_window().id()
    );
    // Destroyed windows keep their display and scale but refuse server queries.
    session.run(window.destroy()).unwrap();
    assert_eq!(window.get_display(), session.display.identity());
    assert_eq!(window.get_scale_factor(), ScaleFactor::default());
    assert!(session.run(window.get_screen()).is_err());
    assert!(session.run(window.get_visual()).is_err());
}

#[test]
fn toplevels_in_a_window_manager_frame_report_frame_offsets_and_root_positions() {
    use crate::gdk_g05_support::{FRAME, WmScene};
    let scene = WmScene::start("g06_frame_geometry");
    let session = &scene.session;
    let window = scene.managed(20, 30, 100, 60);
    let [left, _, top, _] = FRAME;
    // GTK 3.24.52 under xfwm4 (V/probes/g06/wm_geo_probe.c): get_geometry is the offset in the
    // frame, get_position and get_origin the client's root position, the root origin the frame's.
    let geometry = session.run(window.get_geometry()).unwrap();
    assert_eq!(
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (f64::from(left), f64::from(top), 100.0, 60.0)
    );
    let origin = session.run(window.get_origin()).unwrap();
    assert_eq!(
        session.run(window.get_position()).unwrap(),
        (origin.x, origin.y)
    );
    assert_eq!(
        session.run(window.get_root_origin()).unwrap(),
        (origin.x - f64::from(left), origin.y - f64::from(top))
    );
    // Moving a managed toplevel moves its frame there (GTK: frame 50,60, client 55,89).
    session.run(window.move_window(50.0, 60.0)).unwrap();
    assert!(crate::gdk_g05_support::pump_while(
        session,
        crate::gdk_g05_support::WM_WAIT,
        || session.run(window.get_root_origin()).ok() == Some((50.0, 60.0))
    ));
    assert_eq!(
        session.run(window.get_position()).unwrap(),
        (50.0 + f64::from(left), 60.0 + f64::from(top))
    );
    let inner = child(session, &window, (4, 6, 10, 10));
    assert_eq!(session.run(inner.get_position()).unwrap(), (4.0, 6.0));
    let origin = session.run(inner.get_origin()).unwrap();
    assert_eq!(
        (origin.x, origin.y),
        (54.0 + f64::from(left), 66.0 + f64::from(top))
    );
    assert_eq!(session.run(inner.get_root_origin()).unwrap(), (50.0, 60.0));
}
