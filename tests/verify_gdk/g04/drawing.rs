//! Module: hex_toolkit.tests.verify_gdk.g04.drawing
//! Purpose: Prove drawing contexts and the window cairo helpers on a fake server: frame clip,
//! window and cached cairo context, frame validity, direct drawing, readback from the server,
//! window sources and render sync.
//! Created: 2026-11-21
//! Architecture: Each test shows a toplevel on its own FakeX and paints through begin_draw_frame
//! or cairo_create; pixels are read back from the server after a render sync. GTK facts come from
//! V/probes/g04/draw_probe.c (GTK 3.24.52): the clip property keeps the requested region, the
//! cairo clip is the part inside the window, a second frame is refused, ended frames are invalid.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g04_support::{rect, shown_window, wait_for_pixel, window_pixel};
use hex_toolkit::color::{GdkRgba, RgbProfile};
use hex_toolkit::gdk_cairo::{
    GdkRasterContent, GdkRasterContext, GdkRasterError, GdkRasterSurface, cairo_create,
    cairo_get_clip_rectangle, cairo_get_drawing_context, cairo_rectangle, cairo_region,
    cairo_set_source_color, cairo_set_source_pixbuf, cairo_set_source_rgba,
    cairo_set_source_window, pixbuf_get_from_surface, pixbuf_get_from_window,
};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::gdk_window::{GdkWindowError, GdkWindowRegion};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;

const WIDTH: i32 = 40;
const HEIGHT: i32 = 30;
const RED: GdkRgba = GdkRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: GdkRgba = GdkRgba::new(0.0, 0.0, 1.0, 1.0);
const RED_PIXEL: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const BLUE_PIXEL: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);

fn whole() -> GdkWindowRegion {
    GdkWindowRegion::new([rect(0, 0, WIDTH as u32, HEIGHT as u32)])
}

fn red_square(context: &GdkRasterContext, size: i32) {
    cairo_set_source_rgba(context, &RED).unwrap();
    let square = GdkRectangle {
        x: 0,
        y: 0,
        width: size,
        height: size,
    };
    cairo_rectangle(context, &square).unwrap();
    context.fill().unwrap();
}

fn image(width: u32, height: u32) -> GdkRasterSurface {
    GdkRasterSurface::allocate(
        PixelDimensions::new(width, height).unwrap(),
        ScaleFactor::default(),
        RgbProfile::Srgb,
        GdkRasterContent::ColorAlpha,
    )
    .unwrap()
}

#[test]
fn a_frame_keeps_its_requested_clip_window_and_one_cairo_context() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_window(&session, WIDTH, HEIGHT);
    // The requested region reaches past the window on the left and right.
    let requested = GdkWindowRegion::new([rect(-10, 5, 100, 10)]);
    let frame = session.run(window.begin_draw_frame(&requested)).unwrap();
    assert!(frame.is_valid());
    assert_eq!(frame.get_clip().rectangles(), requested.rectangles());
    assert_eq!(
        frame.get_window().native_window(),
        window.native_window(),
        "the window property is the painted window"
    );
    let cairo = frame.get_cairo_context().unwrap();
    assert!(frame.get_cairo_context().unwrap().same_object(&cairo));
    let back = cairo_get_drawing_context(&cairo).expect("the frame's own context");
    assert!(back.is_valid());
    assert_eq!(back.get_clip().rectangles(), requested.rectangles());
    // The cairo clip is the requested region inside the window.
    let clip = cairo_get_clip_rectangle(&cairo).unwrap();
    assert_eq!(
        clip,
        Some(GdkRectangle {
            x: 0,
            y: 5,
            width: WIDTH,
            height: 10
        })
    );
    // One frame at a time, as GTK's critical "already has a drawing context".
    assert!(matches!(
        session.run(window.begin_draw_frame(&whole())),
        Err(GdkWindowError::InvalidDrawingContext)
    ));
    assert!(
        frame.is_valid(),
        "the refused frame leaves the first one alone"
    );
    session.run(window.end_draw_frame(frame.clone())).unwrap();
    // Ended: invalid, but the construct-time clip and window stay readable.
    assert!(!frame.is_valid());
    assert!(!back.is_valid());
    assert_eq!(frame.get_clip().rectangles(), requested.rectangles());
    assert_eq!(frame.get_window().native_window(), window.native_window());
    assert!(matches!(
        frame.get_cairo_context(),
        Err(GdkRasterError::InvalidContext)
    ));
    assert!(!cairo.is_valid());
    assert!(matches!(
        cairo_get_clip_rectangle(&cairo),
        Err(GdkRasterError::InvalidContext)
    ));
    assert!(cairo.fill().is_err());
    // Every helper refuses the ended frame's context instead of drawing outside a paint.
    let square = GdkRectangle {
        x: 0,
        y: 0,
        width: 2,
        height: 2,
    };
    assert!(cairo_rectangle(&cairo, &square).is_err());
    assert!(cairo_region(&cairo, &whole()).is_err());
    assert!(cairo_set_source_rgba(&cairo, &RED).is_err());
    assert!(cairo_set_source_color(&cairo, &GdkColor::default()).is_err());
    let pixbuf = pixbuf_get_from_surface(&image(1, 1), 0, 0, 1, 1).unwrap();
    assert!(cairo_set_source_pixbuf(&cairo, &pixbuf, 0.0, 0.0).is_err());
    assert!(
        session
            .run(cairo_set_source_window(&cairo, &window, 0.0, 0.0))
            .is_err()
    );
    assert!(
        cairo_get_drawing_context(&cairo).is_some(),
        "the cairo context still names its frame, as in GTK"
    );
    assert!(matches!(
        session.run(window.end_draw_frame(frame)),
        Err(GdkWindowError::InvalidDrawingContext)
    ));
    // A new frame is accepted afterwards.
    let next = session.run(window.begin_draw_frame(&whole())).unwrap();
    assert!(next.is_valid());
    session.run(window.end_draw_frame(next)).unwrap();
}

#[test]
fn an_empty_frame_has_an_empty_clip_and_draws_nothing() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_window(&session, WIDTH, HEIGHT);
    let frame = session
        .run(window.begin_draw_frame(&GdkWindowRegion::default()))
        .unwrap();
    assert!(frame.is_valid());
    assert!(
        frame.get_clip().is_empty(),
        "GTK: an empty region, not NULL"
    );
    let cairo = frame.get_cairo_context().unwrap();
    assert_eq!(cairo_get_clip_rectangle(&cairo).unwrap(), None);
    cairo_set_source_rgba(&cairo, &RED).unwrap();
    assert_eq!(cairo.paint().unwrap(), 0, "nothing is inside the clip");
    session.run(window.end_draw_frame(frame)).unwrap();
    // A region wholly outside the window keeps its clip but has no cairo clip either.
    let outside = GdkWindowRegion::new([rect(100, 100, 5, 5)]);
    let frame = session.run(window.begin_draw_frame(&outside)).unwrap();
    assert_eq!(frame.get_clip().rectangles(), outside.rectangles());
    let cairo = frame.get_cairo_context().unwrap();
    assert_eq!(cairo_get_clip_rectangle(&cairo).unwrap(), None);
    session.run(window.end_draw_frame(frame)).unwrap();
}

#[test]
fn frame_pixels_reach_the_server_on_end_and_render_sync() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_window(&session, WIDTH, HEIGHT);
    window.set_background_rgba(Some(BLUE)).unwrap();
    let frame = session.run(window.begin_draw_frame(&whole())).unwrap();
    let cairo = frame.get_cairo_context().unwrap();
    red_square(&cairo, 10);
    session.run(window.end_draw_frame(frame)).unwrap();
    session.run(window.sync_rendering()).unwrap();
    assert_eq!(window_pixel(&session, &window, 2, 2), RED_PIXEL);
    assert_eq!(window_pixel(&session, &window, 20, 20), BLUE_PIXEL);
    // A later frame over part of the window leaves the rest of the previous frame.
    let part = GdkWindowRegion::new([rect(0, 0, 5, 5)]);
    let frame = session.run(window.begin_draw_frame(&part)).unwrap();
    session.run(window.end_draw_frame(frame)).unwrap();
    assert!(wait_for_pixel(&session, &window, 2, 2, BLUE_PIXEL));
    assert_eq!(window_pixel(&session, &window, 7, 7), RED_PIXEL);
    // Render sync is a plain round trip: repeatable, refused once the window is gone.
    session.run(window.sync_rendering()).unwrap();
    session.run(window.sync_rendering()).unwrap();
    session.run(window.destroy()).unwrap();
    assert!(session.run(window.sync_rendering()).is_err());
}

#[test]
fn drawing_contexts_end_with_their_window_or_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_window(&session, WIDTH, HEIGHT);
    let frame = session.run(window.begin_draw_frame(&whole())).unwrap();
    let cairo = frame.get_cairo_context().unwrap();
    session.run(window.destroy()).unwrap();
    assert!(
        !frame.is_valid(),
        "destroying the window abandons the frame"
    );
    assert!(!cairo.is_valid());
    assert!(frame.get_cairo_context().is_err());
    assert!(cairo.paint().is_err());
    assert_eq!(frame.get_clip().rectangles(), whole().rectangles());
    assert!(frame.get_window().is_destroyed());
    assert!(session.run(window.begin_draw_frame(&whole())).is_err());
    assert!(session.run(cairo_create(&window)).is_err());
    // Closing the display ends frames of its windows the same way.
    let other = shown_window(&session, WIDTH, HEIGHT);
    let frame = session.run(other.begin_draw_frame(&whole())).unwrap();
    let cairo = frame.get_cairo_context().unwrap();
    let direct = session.run(cairo_create(&other)).unwrap();
    session.display.close();
    assert!(!frame.is_valid());
    assert!(!cairo.is_valid());
    assert!(frame.get_cairo_context().is_err());
    assert!(cairo_get_clip_rectangle(&cairo).is_err());
    drop(direct);
    drop(frame);
    assert!(
        cairo_get_drawing_context(&cairo).is_none(),
        "the cairo context holds its frame weakly"
    );
}

#[test]
fn cairo_create_draws_directly_outside_a_paint_and_into_the_frame_inside_one() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_window(&session, WIDTH, HEIGHT);
    let direct = session.run(cairo_create(&window)).unwrap();
    assert!(direct.is_valid());
    assert!(cairo_get_drawing_context(&direct).is_none(), "no frame");
    assert_eq!(
        cairo_get_clip_rectangle(&direct).unwrap(),
        Some(GdkRectangle {
            x: 0,
            y: 0,
            width: WIDTH,
            height: HEIGHT
        })
    );
    red_square(&direct, 6);
    assert!(wait_for_pixel(&session, &window, 3, 3, RED_PIXEL));
    // Inside a paint the helper returns a context on the frame, clipped to it.
    let part = GdkWindowRegion::new([rect(10, 10, 8, 6)]);
    let frame = session.run(window.begin_draw_frame(&part)).unwrap();
    let inside = session.run(cairo_create(&window)).unwrap();
    let owner = cairo_get_drawing_context(&inside).expect("the active frame");
    assert_eq!(owner.get_clip().rectangles(), part.rectangles());
    assert_eq!(
        cairo_get_clip_rectangle(&inside).unwrap(),
        Some(GdkRectangle {
            x: 10,
            y: 10,
            width: 8,
            height: 6
        })
    );
    cairo_set_source_rgba(&inside, &BLUE).unwrap();
    assert_eq!(inside.paint().unwrap(), 48, "only the clip is painted");
    session.run(window.end_draw_frame(frame)).unwrap();
    assert!(!inside.is_valid(), "ending the frame ends its contexts");
    assert!(wait_for_pixel(&session, &window, 12, 12, BLUE_PIXEL));
    assert_eq!(window_pixel(&session, &window, 3, 3), RED_PIXEL);
}

#[test]
fn window_readback_copies_server_pixels_and_refuses_hidden_windows() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_window(&session, WIDTH, HEIGHT);
    window.set_background_rgba(Some(BLUE)).unwrap();
    let frame = session.run(window.begin_draw_frame(&whole())).unwrap();
    red_square(&frame.get_cairo_context().unwrap(), 10);
    session.run(window.end_draw_frame(frame)).unwrap();
    session.run(window.sync_rendering()).unwrap();
    let copy = session
        .run(pixbuf_get_from_window(
            &window,
            5,
            5,
            10,
            10,
            RgbProfile::Srgb,
        ))
        .unwrap();
    assert!(!copy.has_alpha(), "a depth-24 window gives an RGB image");
    let dimensions = copy.dimensions();
    assert_eq!((dimensions.width(), dimensions.height()), (10, 10));
    assert_eq!(copy.surface().pixel(0, 0), Some(RED_PIXEL));
    assert_eq!(copy.surface().pixel(9, 9), Some(BLUE_PIXEL));
    // Parts outside the window are black, as GTK's copy of a window-sized surface.
    let edge = session
        .run(pixbuf_get_from_window(
            &window,
            35,
            25,
            10,
            10,
            RgbProfile::Srgb,
        ))
        .unwrap();
    assert_eq!(edge.surface().pixel(0, 0), Some(BLUE_PIXEL));
    assert_eq!(edge.surface().pixel(9, 9), Some(RgbaPixel::BLACK));
    // The window as a cairo source lands at the given origin.
    let target = image(4, 2);
    let context = GdkRasterContext::new(&target).unwrap();
    session
        .run(cairo_set_source_window(&context, &window, -2.0, 0.0))
        .unwrap();
    context.paint().unwrap();
    let painted = pixbuf_get_from_surface(&target, 0, 0, 4, 2).unwrap();
    assert_eq!(painted.surface().pixel(0, 0), Some(RED_PIXEL));
    assert_eq!(painted.surface().pixel(3, 1), Some(RED_PIXEL));
    // Refusals: empty sizes, hidden and destroyed windows (GTK: viewable assertion).
    for (width, height) in [(0, 5), (5, 0), (-1, 5)] {
        assert!(matches!(
            session.run(pixbuf_get_from_window(
                &window,
                0,
                0,
                width,
                height,
                RgbProfile::Srgb
            )),
            Err(GdkRasterError::InvalidSize)
        ));
    }
    let hidden = session.toplevel(0, 0, 20, 20);
    match session.run(pixbuf_get_from_window(
        &hidden,
        0,
        0,
        5,
        5,
        RgbProfile::Srgb,
    )) {
        Err(GdkRasterError::Native(error)) => {
            assert!(matches!(*error, GdkWindowError::NotViewable))
        }
        other => panic!("a hidden window is refused: {:?}", other.err()),
    }
    session.run(window.destroy()).unwrap();
    assert!(
        session
            .run(pixbuf_get_from_window(
                &window,
                0,
                0,
                5,
                5,
                RgbProfile::Srgb
            ))
            .is_err()
    );
    assert!(
        session
            .run(cairo_set_source_window(&context, &window, 0.0, 0.0))
            .is_err()
    );
    assert!(context.is_valid(), "the image context survives the refusal");
}

#[test]
fn child_windows_paint_their_own_frames_and_input_only_windows_cannot() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_window(&session, WIDTH, HEIGHT);
    let windows = hex_toolkit::GdkWindowDisplay::from_native(&session.display).unwrap();
    let parent = hex_toolkit::gdk_window::GdkWindowParent::Window(toplevel.clone());
    let child_attributes = hex_toolkit::gdk_window::GdkWindowAttr {
        x: Some(20),
        y: Some(10),
        width: 10,
        height: 10,
        window_type: hex_toolkit::gdk_window::GdkNativeWindowType::Child,
        ..hex_toolkit::gdk_window::GdkWindowAttr::default()
    };
    let child = session
        .run(hex_toolkit::GdkWindow::new(
            &windows,
            Some(&parent),
            &child_attributes,
        ))
        .unwrap();
    session.run(child.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    // Parent and child frames are independent: both may be open at once.
    let outer = session.run(toplevel.begin_draw_frame(&whole())).unwrap();
    let inner_region = GdkWindowRegion::new([rect(0, 0, 10, 10)]);
    let inner = session.run(child.begin_draw_frame(&inner_region)).unwrap();
    assert!(outer.is_valid() && inner.is_valid());
    assert_eq!(inner.get_window().native_window(), child.native_window());
    let cairo = inner.get_cairo_context().unwrap();
    assert_eq!(
        cairo_get_clip_rectangle(&cairo).unwrap(),
        Some(GdkRectangle {
            x: 0,
            y: 0,
            width: 10,
            height: 10
        }),
        "child coordinates"
    );
    cairo_set_source_rgba(&cairo, &RED).unwrap();
    cairo.paint().unwrap();
    session.run(child.end_draw_frame(inner)).unwrap();
    assert!(
        outer.is_valid(),
        "ending the child frame leaves the parent's"
    );
    assert!(matches!(
        session.run(
            toplevel.end_draw_frame(session.run(child.begin_draw_frame(&inner_region)).unwrap())
        ),
        Err(GdkWindowError::InvalidDrawingContext)
    ));
    session.run(toplevel.end_draw_frame(outer)).unwrap();
    assert!(wait_for_pixel(&session, &toplevel, 25, 15, RED_PIXEL));
    // Input-only windows have nothing to draw.
    let input_attributes = hex_toolkit::gdk_window::GdkWindowAttr {
        width: 10,
        height: 10,
        wclass: hex_toolkit::gdk_window::GdkWindowWindowClass::InputOnly,
        window_type: hex_toolkit::gdk_window::GdkNativeWindowType::Child,
        ..hex_toolkit::gdk_window::GdkWindowAttr::default()
    };
    let input = session
        .run(hex_toolkit::GdkWindow::new(
            &windows,
            Some(&parent),
            &input_attributes,
        ))
        .unwrap();
    assert!(matches!(
        session.run(input.begin_draw_frame(&whole())),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(session.run(cairo_create(&input)).is_err());
}

#[test]
fn a_frame_over_disjoint_rectangles_paints_only_them() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_window(&session, WIDTH, HEIGHT);
    window.set_background_rgba(Some(BLUE)).unwrap();
    let first = session.run(window.begin_draw_frame(&whole())).unwrap();
    session.run(window.end_draw_frame(first)).unwrap();
    let region = GdkWindowRegion::new([rect(2, 2, 4, 4), rect(20, 10, 6, 3)]);
    let frame = session.run(window.begin_draw_frame(&region)).unwrap();
    assert_eq!(frame.get_clip().rectangles(), region.rectangles());
    let cairo = frame.get_cairo_context().unwrap();
    // The clip rectangle is the bounding box of both parts.
    assert_eq!(
        cairo_get_clip_rectangle(&cairo).unwrap(),
        Some(GdkRectangle {
            x: 2,
            y: 2,
            width: 24,
            height: 11
        })
    );
    cairo_set_source_rgba(&cairo, &RED).unwrap();
    assert_eq!(
        cairo.paint().unwrap(),
        16 + 18,
        "only the two parts are painted"
    );
    session.run(window.end_draw_frame(frame)).unwrap();
    assert!(wait_for_pixel(&session, &window, 3, 3, RED_PIXEL));
    assert_eq!(window_pixel(&session, &window, 22, 11), RED_PIXEL);
    assert_eq!(
        window_pixel(&session, &window, 10, 6),
        BLUE_PIXEL,
        "between the parts"
    );
}
