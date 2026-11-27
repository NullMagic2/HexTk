//! Module: hex_toolkit.tests.verify_hex.h06.drawing
//! Purpose: Prove DrawingArea measurement, allocation, ordered draw dispatch and recorded
//! canvas output down to rendered pixels.
//! Created: 2026-11-18
//! Architecture: Draw handlers record fills, strokes and widget paint on the canvas; captured
//! output is translated to the allocation, prepared as a logical scene and rendered on the CPU.

use crate::hex_h06_support::{
    BLUE, GREEN, Log, RED, WHITE, coverage, dejavu, dims, identity_scale, picture, pixel, rect,
    render, srgb, uniform_style,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::drawing_area::{
    DrawingArea, DrawingAreaChangeKind, DrawingAreaDrawControl, DrawingAreaError,
    DrawingAreaWindowPolicy,
};
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::vector_path::{FlattenOptions, PathCommand, PathPoint, PathSnapshot};
use hex_toolkit::vector_render::{
    VectorClipRect, VectorGradientSpread, VectorGradientStop, VectorLinearGradient, VectorPaint,
    VectorPaintFill,
};
use hex_toolkit::vector_stroke::StrokeOptions;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_paint::{WidgetPaintBatch, WidgetPaintSnapshot};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const FRAME: (u32, u32) = (40, 20);
const CALLBACK_CODE: u64 = 7;

fn clip(left: f64, top: f64, right: f64, bottom: f64) -> VectorClipRect {
    VectorClipRect::new(left, top, right, bottom).unwrap()
}

fn render_paint(paint: &hex_toolkit::drawing_area::DrawingAreaPaint) -> CpuSurface {
    let scene = paint
        .prepare_scene(
            dims(FRAME.0, FRAME.1),
            srgb(WHITE),
            identity_scale(),
            RgbProfile::Srgb,
            coverage(),
        )
        .unwrap();
    render(&scene)
}

fn allocated(x: i64, y: i64, width: u32, height: u32) -> DrawingArea {
    let area = DrawingArea::new();
    area.widget().set_visible(true).unwrap();
    area.allocate(rect(x, y, width, height)).unwrap();
    area
}

#[test]
fn drawing_areas_request_only_base_sizes_and_allocate_with_alignment() {
    let area = DrawingArea::new();
    assert_eq!(
        area.snapshot().window_policy,
        DrawingAreaWindowPolicy::ChildWindow
    );
    let zero = area.preferred_size(WidgetLayoutAxis::Horizontal).unwrap();
    assert_eq!(
        (zero.minimum, zero.natural),
        (0, 0),
        "drawing output never requests size"
    );
    area.widget().set_size_request(30, -1).unwrap();
    area.widget().set_margin_start(2).unwrap();
    let request = area.preferred_size(WidgetLayoutAxis::Horizontal).unwrap();
    assert_eq!((request.minimum, request.natural), (32, 32));
    let kinds = Rc::new(RefCell::new(Vec::new()));
    let sink = kinds.clone();
    area.connect_changed(move |change| sink.borrow_mut().push(change.kind));
    area.set_window_policy(DrawingAreaWindowPolicy::ParentWindow)
        .unwrap();
    area.allocate(rect(10, 10, 50, 20)).unwrap();
    assert_eq!(
        area.snapshot().bounds,
        Some(rect(12, 10, 48, 20)),
        "margin applies"
    );
    area.widget()
        .set_alignment(
            WidgetLayoutAxis::Horizontal,
            hex_toolkit::widget_layout::WidgetAlignment::Start,
        )
        .unwrap();
    assert_eq!(
        area.snapshot().bounds,
        None,
        "layout changes drop the allocation"
    );
    area.allocate(rect(10, 10, 50, 20)).unwrap();
    assert_eq!(
        area.snapshot().bounds,
        Some(rect(12, 10, 30, 20)),
        "start alignment uses the request"
    );
    area.set_direction(hex_toolkit::widget_layout::WidgetLayoutDirection::RightToLeft);
    assert_eq!(area.snapshot().bounds, None);
    area.allocate(rect(10, 10, 50, 20)).unwrap();
    assert_eq!(
        area.snapshot().bounds,
        Some(rect(30, 10, 30, 20)),
        "start mirrors to the right; the stored physical left margin stays, as GTK resolves margin-start when set"
    );
    area.allocate(rect(0, 0, 1, 1)).unwrap();
    assert_eq!(
        area.snapshot().bounds,
        Some(rect(2, 0, 1, 1)),
        "a negative adjusted width passes GTK's containment check and floors to one pixel"
    );
    area.allocate(rect(0, 0, 0, 5)).unwrap();
    let floored = area.snapshot().bounds.unwrap();
    assert_eq!(
        (floored.width(), floored.height()),
        (1, 5),
        "empty widths floor to one pixel"
    );
    let huge = rect(0, 0, hex_toolkit::geometry::MAX_PIXEL_DIMENSION + 1, 1);
    assert!(area.allocate(huge).is_err(), "oversized allocations refuse");
    assert_eq!(
        area.snapshot().bounds,
        Some(floored),
        "a refusal keeps the allocation"
    );
    let recorded = kinds.borrow().clone();
    assert_eq!(recorded[0], DrawingAreaChangeKind::WindowPolicy);
    assert!(recorded.contains(&DrawingAreaChangeKind::Allocation));
    assert!(recorded.contains(&DrawingAreaChangeKind::Direction));
    area.widget().destroy();
    assert!(area.snapshot().destroyed && area.snapshot().bounds.is_none());
    assert!(matches!(
        area.capture(None),
        Err(DrawingAreaError::Widget(_))
    ));
}

#[test]
fn draw_handlers_run_in_order_until_handled_and_captures_go_stale() {
    let area = allocated(0, 0, 20, 10);
    assert!(matches!(
        DrawingArea::new().capture(None),
        Err(DrawingAreaError::NotAllocated)
    ));
    let order = Log::default();
    let tokens: Rc<()> = Rc::new(());
    let mut ids = Vec::new();
    for (name, control) in [
        ("first", DrawingAreaDrawControl::Continue),
        ("second", DrawingAreaDrawControl::Handled),
        ("third", DrawingAreaDrawControl::Continue),
    ] {
        let sink = order.clone();
        let held = tokens.clone();
        ids.push(area.connect_draw(move |context, canvas| {
            let _ = &held;
            sink.push(format!("{name} {:?}", context.local_bounds));
            canvas.fill_rectangle(clip(0.0, 0.0, 1.0, 1.0), srgb(RED))?;
            Ok(control)
        }));
    }
    assert!(ids.windows(2).all(|pair| pair[0] != pair[1]));
    let capture = area.capture(None).unwrap();
    assert_eq!(
        capture.context().local_bounds,
        rect(0, 0, 20, 10),
        "origin-zero bounds"
    );
    let paint = capture.draw().unwrap();
    assert_eq!(paint.paints().len(), 2, "output before Handled is kept");
    assert_eq!(order.take().len(), 2);
    assert!(area.disconnect_draw(ids[1]));
    assert!(!area.disconnect_draw(ids[1]));
    assert!(
        !capture.is_current(),
        "membership changes invalidate captures"
    );
    assert!(matches!(
        capture.draw(),
        Err(DrawingAreaError::ObsoleteCapture)
    ));
    let fresh = area.capture(None).unwrap();
    area.queue_draw();
    assert!(matches!(
        fresh.draw(),
        Err(DrawingAreaError::ObsoleteCapture)
    ));
    let rejecting =
        area.connect_draw(|_, _| Err(DrawingAreaError::CallbackRejected(CALLBACK_CODE)));
    assert!(matches!(
        area.capture(None).unwrap().draw(),
        Err(DrawingAreaError::CallbackRejected(CALLBACK_CODE))
    ));
    area.disconnect_draw(rejecting);
    let weak = area.downgrade();
    let mutating = area.connect_draw(move |_, _| {
        if let Some(area) = weak.upgrade() {
            area.queue_draw();
        }
        Ok(DrawingAreaDrawControl::Continue)
    });
    assert!(matches!(
        area.capture(None).unwrap().draw(),
        Err(DrawingAreaError::ObsoleteCapture)
    ));
    area.disconnect_draw(mutating);
    area.widget().set_visible(false).unwrap();
    let hidden = area.capture(None).unwrap().draw().unwrap();
    assert!(hidden.paints().is_empty(), "concealed areas skip callbacks");
    drop((capture, fresh));
    area.widget().destroy();
    assert_eq!(
        Rc::strong_count(&tokens),
        1,
        "destruction releases handler captures"
    );
}

#[test]
fn canvas_fills_and_clips_render_at_the_allocation_offset() {
    let area = allocated(10, 5, 20, 10);
    area.connect_draw(|context, canvas| {
        assert_eq!(context.damage.bounds(), [0.0, 0.0, 20.0, 10.0]);
        canvas.fill_rectangle(clip(0.0, 0.0, 20.0, 10.0), srgb(RED))?;
        canvas.set_clip(clip(5.0, 0.0, 10.0, 10.0));
        canvas.fill_rectangle(clip(0.0, 0.0, 20.0, 10.0), srgb(BLUE))?;
        canvas.set_clip(clip(-100.0, -100.0, 100.0, 100.0));
        assert_eq!(
            canvas.clip().bounds(),
            [0.0, 0.0, 20.0, 10.0],
            "clips stay inside damage"
        );
        canvas.reset_clip();
        canvas.fill_rectangle(clip(18.0, 8.0, 18.0, 9.0), srgb(GREEN))?;
        Ok(DrawingAreaDrawControl::Continue)
    });
    let paint = area.capture(None).unwrap().draw().unwrap();
    assert_eq!(
        paint.fills().unwrap().len(),
        3,
        "an empty rectangle records an empty fill"
    );
    let surface = render_paint(&paint);
    let rows = picture(&surface, &[(WHITE, '.'), (RED, 'r'), (BLUE, 'b')]);
    let expected = format!(
        "{}{}{}{}",
        ".".repeat(10),
        "r".repeat(5),
        "b".repeat(5),
        "r".repeat(10)
    );
    let expected = format!("{expected}{}", ".".repeat(10));
    for (y, row) in rows.iter().enumerate() {
        if (5..15).contains(&y) {
            assert_eq!(row, &expected, "row {y}");
        } else {
            assert_eq!(row, &".".repeat(40), "row {y}");
        }
    }
    let partial = allocated(10, 5, 20, 10);
    partial.connect_draw(|_, canvas| {
        canvas.fill_rectangle(clip(0.0, 0.0, 20.0, 10.0), srgb(RED))?;
        Ok(DrawingAreaDrawControl::Continue)
    });
    let exposed = partial
        .capture(Some(clip(0.0, 0.0, 4.0, 10.0)))
        .unwrap()
        .draw()
        .unwrap();
    let surface = render_paint(&exposed);
    assert_eq!(pixel(&surface, 13, 6), RED);
    assert_eq!(
        pixel(&surface, 14, 6),
        WHITE,
        "damage clips the recorded fill"
    );
}

#[test]
fn strokes_record_one_union_fill_and_refusals_keep_earlier_output() {
    let area = allocated(0, 0, 40, 20);
    let outcome: Rc<RefCell<Vec<String>>> = Rc::default();
    let sink = outcome.clone();
    area.connect_draw(move |_, canvas| {
        let line = PathSnapshot::from_commands(vec![
            PathCommand::Move(PathPoint::new(2.0, 10.0)?),
            PathCommand::Line(PathPoint::new(38.0, 10.0)?),
        ])?
        .flatten(FlattenOptions::default())?;
        let options = StrokeOptions {
            width: 4.0,
            ..StrokeOptions::default()
        };
        let index = canvas.stroke_path(&line, &options, srgb(BLUE))?;
        sink.borrow_mut().push(format!("index {index}"));
        let bad = StrokeOptions {
            width: f64::NAN,
            ..StrokeOptions::default()
        };
        let refused = canvas.stroke_path(&line, &bad, srgb(RED));
        sink.borrow_mut()
            .push(format!("refused {}", refused.is_err()));
        sink.borrow_mut()
            .push(format!("count {}", canvas.paints().len()));
        Ok(DrawingAreaDrawControl::Continue)
    });
    let paint = area.capture(None).unwrap().draw().unwrap();
    assert_eq!(
        outcome.borrow().clone(),
        ["index 0", "refused true", "count 1"]
    );
    let surface = render_paint(&paint);
    for y in 0..20 {
        let expected = if (8..12).contains(&y) { BLUE } else { WHITE };
        assert_eq!(pixel(&surface, 20, y), expected, "row {y}");
    }
    assert_eq!(
        pixel(&surface, 1, 10),
        WHITE,
        "butt caps end at the endpoints"
    );
    assert_eq!(pixel(&surface, 2, 10), BLUE);
    assert_eq!(pixel(&surface, 38, 10), WHITE);
}

#[test]
fn mixed_gradient_and_widget_paint_keep_complete_ordered_inventories() {
    let area = allocated(0, 0, 40, 20);
    let button = hex_toolkit::widget::Button::new("");
    button.widget().set_visible(true).unwrap();
    let widget_paint = WidgetPaintSnapshot::capture_button(&button, rect(20, 0, 20, 20))
        .unwrap()
        .paint(
            dejavu(),
            uniform_style(GREEN, GREEN, GREEN, 0),
            FlattenOptions::default(),
        )
        .unwrap();
    let mut batch = WidgetPaintBatch::new();
    batch.append(&widget_paint).unwrap();
    let batch = Rc::new(batch);
    let source = batch.clone();
    area.connect_draw(move |_, canvas| {
        let gradient = VectorLinearGradient::new(
            PathPoint::new(0.0, 0.0)?,
            PathPoint::new(20.0, 0.0)?,
            VectorGradientSpread::Pad,
            vec![
                VectorGradientStop {
                    offset: 0.0,
                    color: srgb(RED),
                },
                VectorGradientStop {
                    offset: 1.0,
                    color: srgb(BLUE),
                },
            ],
        )
        .map_err(|error| DrawingAreaError::Paint(format!("{error:?}")))?;
        let square = PathSnapshot::from_commands(vec![
            PathCommand::Move(PathPoint::new(0.0, 0.0)?),
            PathCommand::Line(PathPoint::new(20.0, 0.0)?),
            PathCommand::Line(PathPoint::new(20.0, 20.0)?),
            PathCommand::Line(PathPoint::new(0.0, 20.0)?),
            PathCommand::Close,
        ])?
        .flatten(FlattenOptions::default())?;
        let index = canvas.fill_paint(VectorPaintFill {
            path: Arc::new(square),
            paint: VectorPaint::LinearGradient(gradient),
            rule: hex_toolkit::vector_path::PathFillRule::NonZero,
        })?;
        assert_eq!(index, 0);
        let range = canvas.append_widget_paint_batch(&source)?;
        assert_eq!(range.start, 1, "batch indices map from the range start");
        Ok(DrawingAreaDrawControl::Continue)
    });
    let paint = area.capture(None).unwrap().draw().unwrap();
    assert_eq!(paint.paints().len(), 1 + batch.paints().len());
    assert!(matches!(
        paint.fills(),
        Err(DrawingAreaError::MixedPaintInventory)
    ));
    assert!(matches!(
        paint.paints()[0].fill.paint,
        VectorPaint::LinearGradient(_)
    ));
    let surface = render_paint(&paint);
    assert_eq!(
        pixel(&surface, 0, 10),
        hex_toolkit::surface::RgbaPixel::new(252, 0, 44, 255),
        "linear-light mix at t = 0.025, sRGB encoded"
    );
    assert_eq!(
        pixel(&surface, 19, 10),
        hex_toolkit::surface::RgbaPixel::new(44, 0, 252, 255)
    );
    assert_eq!(
        pixel(&surface, 30, 10),
        GREEN,
        "the widget batch paints after the gradient"
    );
}
