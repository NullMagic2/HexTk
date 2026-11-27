//! Module: hex_toolkit.tests.verify_gdk.g02.cursors
//! Purpose: Prove cursor construction from types, names, pixel buffers and surfaces on private
//! Xvfb servers: refused input, construct-only properties, the display cache, images and
//! surfaces, and cursor lifetime across references, windows and display close.
//! Created: 2026-11-21
//! Architecture: Cursors are built on each test's own Xvfb with an empty override theme, so
//! the display's Xcursor theme search decides themed images. GTK 3.24.52 results come from
//! V/probes/g02/grab_probe.c: "none" is the blank cursor, other names are pixmap cursors,
//! unknown names fail, typed and named cursors are cached per display, blank has no image.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::shown_toplevel;
use hex_toolkit::gdk_desktop::{
    GdkCursor, GdkCursorProperty, GdkCursorPropertyValue, GdkCursorSurface, GdkCursorTheme,
    GdkCursorType, GdkDesktopError, MAX_GDK_CURSOR_EDGE,
};
use hex_toolkit::surface::RgbaPixel;

const WATCH: i32 = 150;
const XTERM: i32 = 152;
const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const IMAGE_WIDTH: u32 = 16;
const IMAGE_HEIGHT: u32 = 12;

fn pixels(width: u32, height: u32) -> Vec<RgbaPixel> {
    vec![RED; (width * height) as usize]
}

fn red_surface(hotspot: [f64; 2], scale: [f64; 2]) -> GdkCursorSurface {
    GdkCursorSurface::new(
        IMAGE_WIDTH,
        IMAGE_HEIGHT,
        &pixels(IMAGE_WIDTH, IMAGE_HEIGHT),
        hotspot,
        scale,
    )
    .expect("a valid cursor surface")
}

#[test]
fn cursor_types_are_validated_and_typed_cursors_are_cached_per_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let theme = GdkCursorTheme::default();
    for raw in [WATCH + 1, XTERM + 2, -3, i32::MAX, i32::MIN] {
        assert_eq!(
            GdkCursorType::from_raw(raw),
            Err(GdkDesktopError::InvalidCursorType),
            "{raw}"
        );
    }
    let watch = GdkCursorType::from_raw(WATCH).unwrap();
    let cursor = GdkCursor::new_for_display(&display, watch, &theme).unwrap();
    assert_eq!(cursor.get_cursor_type(), watch);
    assert!(*cursor.get_display() == display);
    assert_eq!(
        cursor.property(GdkCursorProperty::CursorType),
        GdkCursorPropertyValue::CursorType(watch)
    );
    assert_eq!(
        cursor.property(GdkCursorProperty::Display),
        GdkCursorPropertyValue::Display(display.clone())
    );
    let weak = cursor.downgrade();
    drop(cursor);
    assert!(weak.upgrade().is_some(), "the display caches typed cursors");
    let again = GdkCursor::new(&display, watch, &theme).unwrap();
    assert_eq!(again.get_cursor_type(), watch);
    for raw in [0, XTERM, GdkCursorType::BLANK.raw()] {
        let cursor =
            GdkCursor::new_for_display(&display, GdkCursorType::from_raw(raw).unwrap(), &theme);
        assert_eq!(cursor.unwrap().get_cursor_type().raw(), raw);
    }
    assert!(
        GdkCursor::new_for_display(&display, GdkCursorType::PIXMAP, &theme).is_err(),
        "a pixmap cursor needs pixels"
    );
}

#[test]
fn named_cursors_map_none_to_blank_and_refuse_unknown_or_invalid_names() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let theme = GdkCursorTheme::default();
    let none = GdkCursor::new_from_name(&display, "none", &theme).unwrap();
    assert_eq!(none.get_cursor_type(), GdkCursorType::BLANK);
    assert_eq!(
        none.get_image().unwrap(),
        None,
        "the blank cursor has no image"
    );
    assert_eq!(none.get_surface().unwrap(), None);
    let pointer = GdkCursor::new_from_name(&display, "pointer", &theme).unwrap();
    assert_eq!(pointer.get_cursor_type(), GdkCursorType::PIXMAP);
    assert_eq!(pointer.name(), Some("pointer"));
    let weak = pointer.downgrade();
    drop(pointer);
    assert!(weak.upgrade().is_some(), "named cursors are cached too");
    assert!(GdkCursor::new_from_name(&display, "no-such-cursor-name", &theme).is_err());
    assert!(GdkCursor::new_from_name(&display, "", &theme).is_err());
    assert!(GdkCursor::new_from_name(&display, "bad\0name", &theme).is_err());
}

#[test]
fn pixel_cursors_resolve_hotspot_options_and_refuse_bad_images() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let image = pixels(IMAGE_WIDTH, IMAGE_HEIGHT);
    let cursor = GdkCursor::new_from_pixels(
        &display,
        IMAGE_WIDTH,
        IMAGE_HEIGHT,
        &image,
        [-1, -1],
        [Some("3"), Some(" 4")],
    )
    .unwrap();
    assert_eq!(cursor.get_cursor_type(), GdkCursorType::PIXMAP);
    let surface = cursor
        .get_surface()
        .unwrap()
        .expect("the cursor keeps its pixels");
    assert_eq!(
        surface.hotspot(),
        [3.0, 4.0],
        "x_hot/y_hot options give the hotspot"
    );
    assert_eq!(surface.dimensions(), [IMAGE_WIDTH, IMAGE_HEIGHT]);
    let explicit = GdkCursor::new_from_pixels(
        &display,
        IMAGE_WIDTH,
        IMAGE_HEIGHT,
        &image,
        [5, 6],
        [Some("1"), Some("1")],
    )
    .unwrap();
    assert_eq!(
        explicit.get_surface().unwrap().unwrap().hotspot(),
        [5.0, 6.0],
        "explicit hotspots win"
    );
    let image_data = explicit.get_image().unwrap().expect("an image");
    assert_eq!(image_data.hotspot, [5, 6]);
    let refused = |hotspot: [i32; 2], options: [Option<&str>; 2], width: u32| {
        GdkCursor::new_from_pixels(&display, width, IMAGE_HEIGHT, &image, hotspot, options).is_err()
    };
    assert!(
        refused([-1, 0], [None, None], IMAGE_WIDTH),
        "-1 needs the option"
    );
    assert!(refused([-1, 0], [Some("x"), None], IMAGE_WIDTH));
    assert!(refused([-1, 0], [Some("-2"), None], IMAGE_WIDTH));
    assert!(
        refused([IMAGE_WIDTH as i32, 0], [None, None], IMAGE_WIDTH),
        "hotspot outside"
    );
    assert!(
        refused([0, 0], [None, None], IMAGE_WIDTH + 1),
        "pixel count must match"
    );
    assert!(refused([0, 0], [None, None], 0));
}

#[test]
fn surfaces_are_validated_and_kept_with_their_scale() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let invalid = |width: u32, height: u32, hotspot: [f64; 2], scale: [f64; 2]| {
        let count =
            (width.min(MAX_GDK_CURSOR_EDGE + 1) * height.min(MAX_GDK_CURSOR_EDGE + 1)) as usize;
        GdkCursorSurface::new(width, height, &vec![RED; count], hotspot, scale)
    };
    assert_eq!(
        invalid(0, 4, [0.0; 2], [1.0; 2]),
        Err(GdkDesktopError::InvalidImage)
    );
    assert_eq!(
        invalid(MAX_GDK_CURSOR_EDGE + 1, 1, [0.0; 2], [1.0; 2]),
        Err(GdkDesktopError::InvalidImage)
    );
    assert_eq!(
        invalid(4, 4, [0.0; 2], [0.0, 1.0]),
        Err(GdkDesktopError::InvalidImage)
    );
    assert_eq!(
        invalid(4, 4, [0.0; 2], [f64::NAN, 1.0]),
        Err(GdkDesktopError::InvalidImage)
    );
    assert_eq!(
        invalid(4, 4, [4.0, 0.0], [1.0; 2]),
        Err(GdkDesktopError::InvalidHotspot)
    );
    assert_eq!(
        invalid(4, 4, [-0.5, 0.0], [1.0; 2]),
        Err(GdkDesktopError::InvalidHotspot)
    );
    assert!(
        invalid(MAX_GDK_CURSOR_EDGE, 1, [0.0; 2], [1.0; 2]).is_ok(),
        "the largest edge is accepted"
    );

    let surface = red_surface([2.0, 3.0], [2.0, 2.0]);
    let cursor = GdkCursor::new_from_surface(&display, surface.clone()).unwrap();
    drop(surface);
    let kept = cursor.get_surface().unwrap().unwrap();
    assert_eq!(kept.scale(), [2.0, 2.0]);
    assert_eq!(kept.hotspot(), [2.0, 3.0]);
    let image = cursor.get_image().unwrap().unwrap();
    assert_eq!(
        (
            image.surface.dimensions().width(),
            image.surface.dimensions().height()
        ),
        (IMAGE_WIDTH / 2, IMAGE_HEIGHT / 2),
        "the image has the logical size of a scale-2 surface"
    );
    assert_eq!(image.hotspot, [2, 3]);
}

#[test]
fn cursors_are_reference_counted_and_outlive_the_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    let cursor = GdkCursor::new_from_surface(&display, red_surface([0.0; 2], [1.0; 2])).unwrap();
    let extra = cursor.ref_cursor();
    let weak = cursor.downgrade();
    extra.unref();
    assert!(
        weak.upgrade().is_some(),
        "one unref of two references keeps the cursor"
    );
    session.run(window.set_cursor(Some(&cursor))).unwrap();
    cursor.unref();
    let held = window
        .get_cursor()
        .unwrap()
        .expect("the window keeps its cursor");
    assert_eq!(held.get_cursor_type(), GdkCursorType::PIXMAP);
    drop(held);
    session.run(window.set_cursor(None)).unwrap();
    assert!(window.get_cursor().unwrap().is_none());
    assert!(
        weak.upgrade().is_none(),
        "the last reference frees an uncached cursor"
    );

    let theme = GdkCursorTheme::default();
    let watch =
        GdkCursor::new_for_display(&display, GdkCursorType::from_raw(WATCH).unwrap(), &theme)
            .unwrap();
    session.display.close();
    assert_eq!(
        watch.get_cursor_type().raw(),
        WATCH,
        "a cursor keeps its type after close"
    );
    assert!(*watch.get_display() == display);
    assert_eq!(
        watch.property(GdkCursorProperty::Display),
        GdkCursorPropertyValue::Display(display.clone())
    );
    assert_eq!(
        watch.set_property(
            GdkCursorProperty::CursorType,
            GdkCursorPropertyValue::CursorType(GdkCursorType::BLANK)
        ),
        Err(GdkDesktopError::ConstructOnly)
    );
    assert!(GdkCursor::new_for_display(&display, GdkCursorType::BLANK, &theme).is_err());
    assert!(GdkCursor::new_from_name(&display, "watch", &theme).is_err());
    assert!(GdkCursor::new_from_surface(&display, red_surface([0.0; 2], [1.0; 2])).is_err());
    assert!(GdkCursor::new_from_pixels(&display, 1, 1, &[RED], [0, 0], [None, None]).is_err());
}

#[test]
fn construct_only_cursor_properties_refuse_every_write() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let other = FakeSession::open(&fake);
    let cursor =
        GdkCursor::new_for_display(&display, GdkCursorType::BLANK, &GdkCursorTheme::default())
            .unwrap();
    for (property, value) in [
        (
            GdkCursorProperty::CursorType,
            GdkCursorPropertyValue::CursorType(GdkCursorType::X_CURSOR),
        ),
        (
            GdkCursorProperty::CursorType,
            GdkCursorPropertyValue::CursorType(GdkCursorType::BLANK),
        ),
        (
            GdkCursorProperty::Display,
            GdkCursorPropertyValue::Display(other.display.identity()),
        ),
        (
            GdkCursorProperty::Display,
            GdkCursorPropertyValue::Display(display.clone()),
        ),
    ] {
        assert_eq!(
            cursor.set_property(property, value),
            Err(GdkDesktopError::ConstructOnly)
        );
    }
    assert_eq!(cursor.get_cursor_type(), GdkCursorType::BLANK);
    assert!(*cursor.get_display() == display);
    let theirs = GdkCursor::new_for_display(
        &other.display.identity(),
        GdkCursorType::BLANK,
        &GdkCursorTheme::default(),
    )
    .unwrap();
    assert!(
        *theirs.get_display() == other.display.identity(),
        "each cursor names its own display"
    );
    assert!(*theirs.get_display() != display);
    assert_eq!(GdkCursorProperty::CursorType.name(), "cursor-type");
    assert_eq!(GdkCursorProperty::Display.name(), "display");
}

#[test]
fn themed_cursors_carry_the_images_gtk_reads_from_the_theme() {
    const LEFT_PTR: i32 = 68;
    const THEMED_EDGE: u32 = 24;
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let theme = GdkCursorTheme::default();
    let typed = |raw| {
        GdkCursor::new_for_display(&display, GdkCursorType::from_raw(raw).unwrap(), &theme).unwrap()
    };
    let image_of = |cursor: &GdkCursor| {
        let image = cursor.get_image().unwrap().expect("a themed image");
        let dimensions = image.surface.dimensions();
        ((dimensions.width(), dimensions.height()), image.hotspot)
    };
    let watch = typed(WATCH);
    assert_eq!(image_of(&watch), ((THEMED_EDGE, THEMED_EDGE), [11, 11]));
    assert_eq!(image_of(&typed(0)), ((THEMED_EDGE, THEMED_EDGE), [11, 12]));
    assert_eq!(
        image_of(&typed(LEFT_PTR)),
        ((THEMED_EDGE, THEMED_EDGE), [3, 1])
    );
    let named = GdkCursor::new_from_name(&display, "watch", &theme).unwrap();
    assert_eq!(image_of(&named), ((THEMED_EDGE, THEMED_EDGE), [11, 11]));
    let surface = watch.get_surface().unwrap().unwrap();
    assert_eq!(surface.dimensions(), [THEMED_EDGE, THEMED_EDGE]);
    assert_eq!(surface.hotspot(), [11.0, 11.0]);
    session.display.close();
    assert_eq!(
        image_of(&watch),
        ((THEMED_EDGE, THEMED_EDGE), [11, 11]),
        "a loaded image outlives the display"
    );
    assert_eq!(
        watch.get_surface().unwrap().unwrap().dimensions(),
        [THEMED_EDGE, THEMED_EDGE]
    );
    assert_eq!(
        watch.property(GdkCursorProperty::CursorType),
        GdkCursorPropertyValue::CursorType(GdkCursorType::from_raw(WATCH).unwrap())
    );
}
