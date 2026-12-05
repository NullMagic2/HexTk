//! Module: hex_toolkit.tests.verify_hex.c4.drawing
//! Purpose: Prove DrawingArea request, extent, capacity, stroke and scene boundaries and the
//! lifetime of recorded output past capture invalidation and destroy.
//! Created: 2026-11-30
//! Architecture: Draw handlers record into the canvas and report each step's outcome through
//! a shared log; recorded output is prepared as a logical scene and rendered on the CPU.

use crate::hex_h06b_support::{
    BLUE, Log, RED, WHITE, coverage, dims, identity_scale, pixel, rect, render, srgb,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::drawing_area::{DrawingArea, DrawingAreaDrawControl, DrawingAreaError};
use hex_toolkit::geometry::MAX_PIXEL_DIMENSION;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::vector_path::{FlattenOptions, PathCommand, PathPoint, PathSnapshot};
use hex_toolkit::vector_render::{MAX_VECTOR_FILL_JOBS, VectorClipRect};
use hex_toolkit::vector_stroke::StrokeOptions;
use hex_toolkit::widget_layout::WidgetLayoutAxis;

fn clip(left: f64, top: f64, right: f64, bottom: f64) -> VectorClipRect {
    VectorClipRect::new(left, top, right, bottom).unwrap()
}

fn allocated(x: i64, y: i64, width: u32, height: u32) -> DrawingArea {
    let area = DrawingArea::new();
    area.widget().set_visible(true).unwrap();
    area.allocate(rect(x, y, width, height)).unwrap();
    area
}

#[test]
fn drawing_requests_add_margins_to_a_zero_core_and_refuse_invalid_size_requests() {
    let area = DrawingArea::new();
    let widget = area.widget();
    for axis in [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical] {
        let size = area.preferred_size(axis).unwrap();
        assert_eq!((size.minimum, size.natural), (0, 0));
    }
    // gtk_widget_set_size_request: -1 unsets, 0 becomes 1, below -1 is refused.
    widget.set_size_request(0, -1).unwrap();
    let zero = area.preferred_size(WidgetLayoutAxis::Horizontal).unwrap();
    assert_eq!((zero.minimum, zero.natural), (1, 1));
    assert!(widget.set_size_request(-2, 5).is_err());
    assert!(widget.set_size_request(5, -2).is_err());
    assert_eq!(
        area.preferred_size(WidgetLayoutAxis::Horizontal)
            .unwrap()
            .minimum,
        1,
        "a refused request keeps the previous one"
    );
    widget.set_size_request(30, 20).unwrap();
    widget.set_margin_start(3).unwrap();
    widget.set_margin_end(4).unwrap();
    widget.set_margin_top(i16::MAX).unwrap();
    widget.set_margin_bottom(i16::MAX).unwrap();
    let horizontal = area.preferred_size(WidgetLayoutAxis::Horizontal).unwrap();
    assert_eq!((horizontal.minimum, horizontal.natural), (37, 37));
    let vertical = area.preferred_size(WidgetLayoutAxis::Vertical).unwrap();
    assert_eq!(
        vertical.minimum,
        20 + 2 * i32::from(i16::MAX),
        "the largest margins still add exactly"
    );
    // Allocation sides above the policy refuse; destroy keeps the request readable.
    assert!(matches!(
        area.allocate(rect(0, 0, MAX_PIXEL_DIMENSION + 1, 10)),
        Err(_)
    ));
    widget.destroy();
    assert_eq!(
        area.preferred_size(WidgetLayoutAxis::Horizontal)
            .unwrap()
            .minimum,
        37
    );
    assert!(area.allocate(rect(0, 0, 10, 10)).is_err());
}

#[test]
fn canvas_admission_refuses_capacity_and_extent_overflow_atomically() {
    let area = allocated(0, 0, 20, 10);
    let log = Log::default();
    let sink = log.clone();
    area.connect_draw(move |_, canvas| {
        // Fill the job capacity exactly, then one more refuses without changing the count.
        for _ in 0..MAX_VECTOR_FILL_JOBS {
            canvas.fill_rectangle(clip(0.0, 0.0, 1.0, 1.0), srgb(RED))?;
        }
        let refused = canvas.fill_rectangle(clip(0.0, 0.0, 1.0, 1.0), srgb(RED));
        sink.push(format!(
            "full {} {}",
            matches!(refused, Err(DrawingAreaError::Capacity)),
            canvas.paints().len()
        ));
        let batch = canvas.paints()[..2].to_vec();
        let refused = canvas.append_paints(batch);
        sink.push(format!(
            "batch {} {}",
            matches!(refused, Err(DrawingAreaError::Capacity)),
            canvas.paints().len()
        ));
        Ok(DrawingAreaDrawControl::Continue)
    });
    let paint = area.capture(None).unwrap().draw().unwrap();
    assert_eq!(
        log.take(),
        [
            format!("full true {MAX_VECTOR_FILL_JOBS}"),
            format!("batch true {MAX_VECTOR_FILL_JOBS}")
        ]
    );
    assert_eq!(paint.paints().len(), MAX_VECTOR_FILL_JOBS);

    // A rectangle far beyond the body is admitted and clipped to the exposed damage; fractional
    // and empty rectangles are admitted too.
    let bounded = allocated(0, 0, 20, 10);
    let sink = log.clone();
    bounded.connect_draw(move |_, canvas| {
        let huge = f64::from(MAX_PIXEL_DIMENSION) * 4.0;
        let far = canvas.fill_rectangle(clip(-huge, -huge, huge, huge), srgb(RED));
        sink.push(format!("far {:?} {}", far.err(), canvas.paints().len()));
        canvas.fill_rectangle(clip(0.5, 0.25, 4.75, 9.5), srgb(BLUE))?;
        canvas.fill_rectangle(clip(3.0, 3.0, 3.0, 8.0), srgb(RED))?;
        sink.push(format!("kept {}", canvas.paints().len()));
        Ok(DrawingAreaDrawControl::Continue)
    });
    let paint = bounded.capture(None).unwrap().draw().unwrap();
    let entries = log.take();
    assert_eq!(entries, ["far None 1", "kept 3"]);
    let surface = render(
        &paint
            .prepare_scene(
                dims(20, 10),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
            )
            .unwrap(),
    );
    assert_eq!(pixel(&surface, 2, 5), BLUE);
    assert_eq!(pixel(&surface, 6, 5), RED, "the far fill covers the body");
    assert_eq!(pixel(&surface, 19, 9), RED, "clipped at the body edge");
}

#[test]
fn strokes_refuse_bad_widths_and_empty_geometry_still_records_one_fill() {
    let area = allocated(0, 0, 40, 20);
    let log = Log::default();
    let sink = log.clone();
    area.connect_draw(move |_, canvas| {
        let line = PathSnapshot::from_commands(vec![
            PathCommand::Move(PathPoint::new(2.0, 10.0)?),
            PathCommand::Line(PathPoint::new(38.0, 10.0)?),
        ])?
        .flatten(FlattenOptions::default())?;
        for width in [0.0, -1.0, f64::INFINITY] {
            let options = StrokeOptions {
                width,
                ..StrokeOptions::default()
            };
            let refused = canvas.stroke_path(&line, &options, srgb(RED));
            sink.push(format!("width {width} refused {}", refused.is_err()));
        }
        let empty = PathSnapshot::from_commands(Vec::new())?.flatten(FlattenOptions::default())?;
        let index = canvas.stroke_path(&empty, &StrokeOptions::default(), srgb(BLUE))?;
        sink.push(format!(
            "empty index {index} count {}",
            canvas.paints().len()
        ));
        Ok(DrawingAreaDrawControl::Continue)
    });
    let paint = area.capture(None).unwrap().draw().unwrap();
    assert_eq!(
        log.take(),
        [
            "width 0 refused false",
            "width -1 refused true",
            "width inf refused true",
            "empty index 1 count 2"
        ]
    );
    assert_eq!(
        paint.fills().unwrap().len(),
        2,
        "a zero-width stroke (cairo accepts width 0) and the empty stroke record empty fills"
    );
    let surface = render(
        &paint
            .prepare_scene(
                dims(40, 20),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
            )
            .unwrap(),
    );
    assert!(surface.pixels().iter().all(|p| *p == WHITE));
}

#[test]
fn recorded_output_outlives_capture_invalidation_and_destroy_and_scales_fractional_edges() {
    let area = allocated(4, 2, 10, 6);
    area.connect_draw(|_, canvas| {
        canvas.fill_rectangle(clip(0.0, 0.0, 10.0, 6.0), srgb(RED))?;
        Ok(DrawingAreaDrawControl::Continue)
    });
    let capture = area.capture(None).unwrap();
    let paint = capture.draw().unwrap();
    let again = capture.draw().unwrap();
    assert_eq!(
        paint.paints().len(),
        again.paints().len(),
        "drawing twice is stable"
    );

    // Damage outside the body clips everything recorded.
    let outside = area
        .capture(Some(clip(50.0, 50.0, 60.0, 60.0)))
        .unwrap()
        .draw()
        .unwrap();
    let blank = render(
        &outside
            .prepare_scene(
                dims(20, 10),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
            )
            .unwrap(),
    );
    assert!(blank.pixels().iter().all(|p| *p == WHITE));

    // A rational output scale moves the allocation edges to scaled physical pixels.
    let scale = ScaleFactor::new(3, 2).unwrap();
    let scaled = paint
        .prepare_scene(
            dims(20, 10),
            srgb(WHITE),
            scale,
            RgbProfile::Srgb,
            coverage(),
        )
        .unwrap();
    let surface = render(&scaled);
    assert_eq!(pixel(&surface, 6, 3), RED, "4 * 1.5 = 6 starts the fill");
    assert_eq!(pixel(&surface, 5, 3), WHITE);
    assert_eq!(pixel(&surface, 20, 11), RED, "(4 + 10) * 1.5 = 21 ends it");
    assert_eq!(pixel(&surface, 21, 11), WHITE);

    // Invalidation and destroy end captures, not output already recorded.
    area.queue_draw();
    assert!(matches!(
        capture.draw(),
        Err(DrawingAreaError::ObsoleteCapture)
    ));
    area.widget().destroy();
    assert!(area.capture(None).is_err());
    let after = render(
        &paint
            .prepare_scene(
                dims(20, 10),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
            )
            .unwrap(),
    );
    assert_eq!(pixel(&after, 5, 3), RED);
    assert_eq!(pixel(&after, 3, 3), WHITE);
}
