//! Module: hex_toolkit.tests.verify_hidpi_backing
//! Purpose: Verify X11 backing-resource lifetime and native uploads across scale/size changes.
//! Created: 2026-11-25
//! Architecture: Private Xvfb windows exercise public frame/direct APIs and real server readback.
//! Manual future polling exposes in-flight upload boundaries without timing sleeps or test hooks.

#[path = "verify_gdk/fakes.rs"]
mod fakes;

use fakes::{FakeSession, FakeX};
use hex_toolkit::gdk_cairo::{GdkRasterError, cairo_create};
use hex_toolkit::gdk_window::{GdkWindowError, GdkWindowRegion};
use hex_toolkit::{
    GdkWindow, PixelDimensions, PixelRect, ProfiledColor, RenderBackend, RenderSettings, Renderer,
    RgbProfile, RgbaPixel, ScaleFactor,
};
use std::future::Future;
use std::task::{Context, Poll, Waker};

const WIDTH: u32 = 40;
const HEIGHT: u32 = 24;
const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const GREEN: RgbaPixel = RgbaPixel::new(0, 255, 0, 255);
const BLUE: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);

fn shown(session: &FakeSession) -> GdkWindow {
    let window = session.toplevel(0, 0, WIDTH as i32, HEIGHT as i32);
    session.run(window.show()).unwrap();
    window
}

#[test]
fn canceling_anchor_placement_restores_native_monitor_following() {
    use hex_toolkit::gdk_window::{GdkAnchorHints, GdkGravity};
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let parent = shown(&session);
    let popup = shown(&session);
    session.run(popup.set_transient_for(Some(&parent))).unwrap();
    session.run(popup.set_follow_output_scale(true)).unwrap();
    let mut placement = Box::pin(popup.move_to_rect(
        hex_toolkit::geometry::GdkRectangle {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        },
        GdkGravity::SouthWest,
        GdkGravity::NorthWest,
        GdkAnchorHints::SLIDE,
        0,
        0,
    ));
    let mut task = Context::from_waker(Waker::noop());
    server.while_paused(|| {
        assert!(matches!(placement.as_mut().poll(&mut task), Poll::Pending));
        let mut follow = Box::pin(popup.refresh_output_scale());
        assert!(
            matches!(follow.as_mut().poll(&mut task), Poll::Ready(Ok(false))),
            "intermediate native geometry cannot override an active anchor placement"
        );
        drop(follow);
        drop(placement);
        let mut resumed = Box::pin(popup.refresh_output_scale());
        assert!(
            matches!(resumed.as_mut().poll(&mut task), Poll::Pending),
            "canceling placement must restore the ordinary native monitor query"
        );
    });
    assert!(popup.follows_output_scale());
    session.run(popup.refresh_output_scale()).unwrap();
}

fn whole(width: u32, height: u32) -> GdkWindowRegion {
    GdkWindowRegion::new([PixelRect::new(0, 0, width, height).unwrap()])
}

fn paint(session: &FakeSession, window: &GdkWindow, color: RgbaPixel) {
    let geometry = session.run(window.get_geometry()).unwrap().native.geometry;
    let bounds = whole(u32::from(geometry.width), u32::from(geometry.height));
    let frame = session.run(window.begin_draw_frame(&bounds)).unwrap();
    frame.fill(bounds.rectangles()[0], color).unwrap();
    session.run(window.end_draw_frame(frame)).unwrap();
}

#[test]
fn direct_contexts_are_retired_when_scale_changes_and_does_not_resurrect_on_return() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = shown(&session);
    let old = session.run(cairo_create(&window)).unwrap();
    window
        .set_scale_factor(ScaleFactor::new(5, 4).unwrap())
        .unwrap();
    assert!(
        !old.is_valid(),
        "direct drawing must not retain the old backing scale"
    );
    window.set_scale_factor(ScaleFactor::default()).unwrap();
    assert!(
        !old.is_valid(),
        "a return to the same ratio must not resurrect retired pixels"
    );
    assert!(matches!(old.paint(), Err(GdkRasterError::InvalidContext)));
    paint(&session, &window, GREEN);
    let image = session
        .run(window.read_image(session.run(window.get_geometry()).unwrap().native.geometry))
        .unwrap();
    assert!(image.pixels().iter().all(|pixel| *pixel == GREEN));
}

#[test]
fn resize_retires_both_frame_and_direct_contexts_at_unchanged_scale() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = shown(&session);
    let direct = session.run(cairo_create(&window)).unwrap();
    let frame = session
        .run(window.begin_draw_frame(&whole(WIDTH, HEIGHT)))
        .unwrap();
    session
        .run(window.resize(f64::from(WIDTH + 8), f64::from(HEIGHT + 4)))
        .unwrap();
    assert!(
        !frame.is_valid(),
        "native resize must retire an old-sized frame before another upload"
    );
    assert!(!direct.is_valid());
    assert!(matches!(
        session.run(window.end_draw_frame(frame)),
        Err(GdkWindowError::InvalidDrawingContext)
    ));
    paint(&session, &window, BLUE);
    let image = session
        .run(window.read_image(session.run(window.get_geometry()).unwrap().native.geometry))
        .unwrap();
    assert_eq!(
        image.dimensions(),
        PixelDimensions::new(WIDTH + 8, HEIGHT + 4).unwrap()
    );
    assert!(image.pixels().iter().all(|pixel| *pixel == BLUE));
}

#[test]
fn position_only_changes_and_noop_resize_keep_backing_contexts_usable() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = shown(&session);
    let direct = session.run(cairo_create(&window)).unwrap();
    let frame = session
        .run(window.begin_draw_frame(&whole(WIDTH, HEIGHT)))
        .unwrap();
    session.run(window.move_window(20.0, 30.0)).unwrap();
    session
        .run(window.resize(f64::from(WIDTH), f64::from(HEIGHT)))
        .unwrap();
    assert!(frame.is_valid());
    assert!(direct.is_valid());
    frame
        .fill(PixelDimensions::new(WIDTH, HEIGHT).unwrap().bounds(), RED)
        .unwrap();
    session.run(window.end_draw_frame(frame)).unwrap();
}

#[test]
fn an_ending_frame_keeps_upload_authority_until_completion_or_backing_change() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = shown(&session);
    let direct = session.run(cairo_create(&window)).unwrap();
    let frame = session
        .run(window.begin_draw_frame(&whole(WIDTH, HEIGHT)))
        .unwrap();
    frame
        .fill(PixelDimensions::new(WIDTH, HEIGHT).unwrap().bounds(), RED)
        .unwrap();
    let mut upload = Box::pin(window.end_draw_frame(frame));
    let mut task = Context::from_waker(Waker::noop());
    server.while_paused(|| assert!(matches!(upload.as_mut().poll(&mut task), Poll::Pending)));
    assert!(
        matches!(
            session.run(window.begin_draw_frame(&whole(WIDTH, HEIGHT))),
            Err(GdkWindowError::InvalidDrawingContext)
        ),
        "another frame cannot reuse an uploading backing"
    );
    assert!(
        !direct.is_valid(),
        "direct writes cannot mutate an uploading backing"
    );
    window
        .set_scale_factor(ScaleFactor::new(3, 2).unwrap())
        .unwrap();
    session
        .run(window.resize(f64::from(WIDTH), f64::from(HEIGHT)))
        .unwrap();
    paint(&session, &window, GREEN);
    assert!(matches!(
        session.run(upload),
        Err(GdkWindowError::InvalidDrawingContext)
    ));
    let image = session
        .run(window.read_image(session.run(window.get_geometry()).unwrap().native.geometry))
        .unwrap();
    assert!(
        image.pixels().iter().all(|pixel| *pixel == GREEN),
        "obsolete red upload cannot overwrite the replacement backing"
    );
}

#[test]
fn canceling_an_upload_releases_the_frame_and_keeps_full_redraw_pending() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = shown(&session);
    session.run(window.get_update_area()).unwrap();
    let frame = session
        .run(window.begin_draw_frame(&whole(WIDTH, HEIGHT)))
        .unwrap();
    let retained = frame.clone();
    let mut upload = Box::pin(window.end_draw_frame(frame));
    let mut task = Context::from_waker(Waker::noop());
    server.while_paused(|| assert!(matches!(upload.as_mut().poll(&mut task), Poll::Pending)));
    drop(upload);
    assert!(!retained.is_valid());
    let damage = session.run(window.get_update_area()).unwrap();
    assert_eq!(
        damage,
        whole(WIDTH, HEIGHT),
        "canceled upload requires a complete replacement frame"
    );
    paint(&session, &window, GREEN);
}

#[test]
fn selected_renderer_pixels_reach_each_new_native_backing_at_fractional_scales() {
    use hex_toolkit::{FillMode, RenderFill};
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = shown(&session);
    let dimensions = PixelDimensions::new(WIDTH, HEIGHT).unwrap();
    let fills = [RenderFill {
        rectangle: PixelRect::new(0, 0, WIDTH / 2, HEIGHT).unwrap(),
        color: ProfiledColor::from_pixel(RED, RgbProfile::Srgb),
        mode: FillMode::Replace,
    }];
    for renderer in [Renderer::software(), Renderer::new()] {
        for (n, d) in [(1, 1), (5, 4), (3, 2), (2, 1), (1, 1)] {
            let scale = ScaleFactor::new(n, d).unwrap();
            window.set_scale_factor(scale).unwrap();
            session
                .run(window.resize(f64::from(WIDTH), f64::from(HEIGHT)))
                .unwrap();
            let rendered = renderer
                .render(
                    dimensions,
                    ProfiledColor::from_pixel(BLUE, RgbProfile::Srgb),
                    &fills,
                    RenderSettings {
                        scale,
                        profile: RgbProfile::Srgb,
                    },
                )
                .unwrap();
            eprintln!(
                "native render {n}/{d}: {:?}; {:?}",
                rendered.report.backend, rendered.report.device_name
            );
            if rendered.report.backend == RenderBackend::Cpu {
                assert!(rendered.report.fallback.is_some());
            }
            let frame = session
                .run(window.begin_draw_frame(&GdkWindowRegion::new([
                    rendered.surface.dimensions().bounds(),
                ])))
                .unwrap();
            frame
                .blit(
                    &rendered.surface,
                    rendered.surface.dimensions().bounds(),
                    0,
                    0,
                )
                .unwrap();
            session.run(window.end_draw_frame(frame)).unwrap();
            let geometry = session.run(window.get_geometry()).unwrap().native.geometry;
            let image = session.run(window.read_image(geometry)).unwrap();
            assert_eq!(image.dimensions(), rendered.surface.dimensions());
            assert_eq!(image.pixels(), rendered.surface.pixels());
        }
    }
}

#[test]
fn external_resize_observation_retires_old_backing_before_repaint() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = shown(&session);
    let direct = session.run(cairo_create(&window)).unwrap();
    let frame = session
        .run(window.begin_draw_frame(&whole(WIDTH, HEIGHT)))
        .unwrap();
    server.tool_ok(
        "xdotool",
        &[
            "windowsize",
            "--sync",
            &window.native_window().id().to_string(),
            &(WIDTH + 8).to_string(),
            &(HEIGHT + 4).to_string(),
        ],
    );
    let observed = session.run(window.get_geometry()).unwrap();
    assert_eq!(u32::from(observed.native.geometry.width), WIDTH + 8);
    assert!(
        !direct.is_valid(),
        "observed server resize must retire direct backing access"
    );
    assert!(!frame.is_valid());
    paint(&session, &window, GREEN);
}

#[test]
fn acquiring_a_frame_retries_geometry_superseded_by_a_scale_resize() {
    let server = FakeX::plain();
    let session = FakeSession::open(&server);
    let window = shown(&session);
    let damage = whole(WIDTH * 2, HEIGHT * 2);
    let mut acquire = Box::pin(window.begin_draw_frame(&damage));
    let mut task = Context::from_waker(Waker::noop());
    server.while_paused(|| assert!(matches!(acquire.as_mut().poll(&mut task), Poll::Pending)));
    window
        .set_scale_factor(ScaleFactor::new(3, 2).unwrap())
        .unwrap();
    session
        .run(window.resize(f64::from(WIDTH), f64::from(HEIGHT)))
        .unwrap();
    let frame = session.run(acquire).unwrap();
    let cairo = frame.get_cairo_context().unwrap();
    cairo
        .set_source_rgba(hex_toolkit::GdkRgba::new(0.0, 1.0, 0.0, 1.0))
        .unwrap();
    let physical = PixelDimensions::new(WIDTH * 3 / 2, HEIGHT * 3 / 2).unwrap();
    assert_eq!(
        cairo.paint().unwrap(),
        physical.pixel_count() as usize,
        "allocation must use the latest native dimensions, not the completed old query"
    );
    session.run(window.end_draw_frame(frame)).unwrap();
    let image = session
        .run(window.read_image(session.run(window.get_geometry()).unwrap().native.geometry))
        .unwrap();
    assert_eq!(image.dimensions(), physical);
    assert!(image.pixels().iter().all(|pixel| *pixel == GREEN));
}
