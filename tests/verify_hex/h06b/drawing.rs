//! Module: hex_toolkit.tests.verify_hex.h06b.drawing
//! Purpose: Prove DrawingArea canvases that adopt widget paint, CSS backgrounds and batches
//! keep intrinsic clips, damage and LinearSamples requirements, and that every member is
//! terminal after destroy without retaining callbacks.
//! Created: 2026-11-24
//! Architecture: Draw handlers append real widget paint (selected Label foregrounds, CSS
//! gradient Buttons) to the canvas; captured output is translated to the allocation and
//! rendered on the CPU, then the sources are destroyed and the output rendered again.

use crate::hex_h06b_support::{
    BLACK, BLUE, GREEN, RED, WHITE, count, coverage, dejavu, dims, identity_scale, pixel, rect,
    render, srgb, text_style, uniform_style,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::{CssNode, CssState, CssStylesheet, resolve_css};
use hex_toolkit::drawing_area::{
    DrawingArea, DrawingAreaDrawControl, DrawingAreaError, DrawingAreaWindowPolicy,
};
use hex_toolkit::vector_path::{FlattenOptions, PathCommand, PathPoint, PathSnapshot};
use hex_toolkit::vector_render::{VectorClipRect, VectorCompositing, VectorPaint};
use hex_toolkit::vector_stroke::{StrokeGeometry, StrokeOptions};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_paint::{
    WidgetLabelSelectionPolicy, WidgetPaintBatch, WidgetPaintSnapshot,
};
use std::cell::RefCell;
use std::rc::Rc;

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn clip(left: f64, top: f64, right: f64, bottom: f64) -> VectorClipRect {
    VectorClipRect::new(left, top, right, bottom).unwrap()
}

fn allocated(width: u32, height: u32) -> DrawingArea {
    let area = DrawingArea::new();
    area.widget().set_visible(true).unwrap();
    area.allocate(rect(0, 0, width, height)).unwrap();
    area
}

fn selected_label_paint() -> hex_toolkit::widget_paint::WidgetPaint {
    let label = Label::new("ll");
    label.widget().set_visible(true).unwrap();
    label.set_xalign(0.0).unwrap();
    label.set_yalign(0.0).unwrap();
    label.set_selectable(true).unwrap();
    label.select_region(1, 2).unwrap();
    let paint = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40))
        .unwrap()
        .paint_label_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            0.0,
            WidgetLabelSelectionPolicy::BackgroundAndForeground {
                background: srgb(BLUE),
                foreground: srgb(GREEN),
            },
        )
        .unwrap();
    label.widget().destroy();
    paint
}

fn gradient_button(width: u32) -> hex_toolkit::widget_paint::WidgetBackgroundPaint {
    let sheet = CssStylesheet::parse(
        "button { background-image: linear-gradient(to right, #ff0000, #0000ff); }",
        600,
    )
    .unwrap();
    let style = resolve_css(
        &[&sheet],
        &[CssNode::new("button", None, &[], CssState::default()).unwrap()],
    )
    .unwrap();
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let paint = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, width, 4))
        .unwrap()
        .paint(dejavu(), uniform_style(GREEN, GREEN, GREEN, 0), flat())
        .unwrap()
        .with_background_image(Some(&style))
        .unwrap();
    button.widget().destroy();
    paint
}

fn scene(
    paint: &hex_toolkit::drawing_area::DrawingAreaPaint,
    width: u32,
    height: u32,
) -> hex_toolkit::surface::CpuSurface {
    render(
        &paint
            .prepare_scene(
                dims(width, height),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
            )
            .unwrap(),
    )
}

#[test]
fn canvases_adopt_widget_paint_with_linear_samples_intrinsic_clips_and_damage() {
    let area = allocated(40, 40);
    let label = Rc::new(selected_label_paint());
    let source = label.clone();
    area.connect_draw(move |_, canvas| {
        canvas.append_widget_paint(&source)?;
        Ok(DrawingAreaDrawControl::Continue)
    });
    let paint = area.capture(None).unwrap().draw().unwrap();
    assert!(
        paint.requires_linear_samples(),
        "selected foregrounds keep LinearSamples"
    );
    assert_eq!(paint.paints().len(), label.fills().len());
    let surface = scene(&paint, 40, 40);
    assert!(count(&surface, GREEN) > 0 && count(&surface, BLACK) > 0);
    assert!(
        paint
            .prepare_scene(
                dims(40, 40),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage()
            )
            .is_ok()
    );
    let damaged = area
        .capture(Some(clip(0.0, 0.0, 9.0, 40.0)))
        .unwrap()
        .draw()
        .unwrap();
    let cut = scene(&damaged, 40, 40);
    assert_eq!(
        count(&cut, GREEN),
        0,
        "damage intersects the second glyph away"
    );
    assert!(count(&cut, BLACK) > 0);
    assert!(damaged.requires_linear_samples());

    let mixed = allocated(40, 4);
    let background = Rc::new(gradient_button(40));
    let mut batch = WidgetPaintBatch::new();
    batch.append(&selected_label_paint()).unwrap();
    let batch = Rc::new(batch);
    let (bg, held) = (background.clone(), batch.clone());
    let ranges = Rc::new(RefCell::new(Vec::new()));
    let sink = ranges.clone();
    mixed.connect_draw(move |_, canvas| {
        canvas.set_clip(clip(0.0, 0.0, 30.0, 4.0));
        sink.borrow_mut()
            .push(canvas.append_widget_background_paint(&bg)?);
        canvas.reset_clip();
        sink.borrow_mut()
            .push(canvas.append_widget_paint_batch(&held)?);
        Ok(DrawingAreaDrawControl::Continue)
    });
    let output = mixed.capture(None).unwrap().draw().unwrap();
    let recorded = ranges.borrow().clone();
    assert_eq!(recorded[0], 0..background.paints().len());
    assert_eq!(
        recorded[1].start,
        background.paints().len(),
        "ranges continue in order"
    );
    assert!(matches!(
        output.fills(),
        Err(DrawingAreaError::MixedPaintInventory)
    ));
    assert!(
        output.requires_linear_samples(),
        "the batch's requirement survives adoption"
    );
    assert!(matches!(
        output.paints()[background.image_fill.unwrap()].fill.paint,
        VectorPaint::LinearGradient(_)
    ));
    let surface = render(
        &output
            .prepare_scene(
                dims(40, 4),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
            )
            .unwrap()
            .with_compositing(VectorCompositing::LinearSamples),
    );
    let start = pixel(&surface, 0, 2);
    assert!(
        start.red > 200 && start.green == 0,
        "gradient start {start:?}"
    );
    assert_eq!(
        pixel(&surface, 35, 2),
        WHITE,
        "the canvas clip cut the background at 30"
    );
    mixed.widget().destroy();
    area.widget().destroy();
    assert_eq!(
        render(
            &output
                .prepare_scene(
                    dims(40, 4),
                    srgb(WHITE),
                    identity_scale(),
                    RgbProfile::Srgb,
                    coverage()
                )
                .unwrap()
                .with_compositing(VectorCompositing::LinearSamples)
        )
        .pixels(),
        surface.pixels(),
        "draw output owns its paint after every source is destroyed"
    );
}

#[test]
fn prepared_strokes_and_refused_appends_keep_earlier_canvas_output() {
    let area = allocated(40, 20);
    let outcome = Rc::new(RefCell::new(Vec::new()));
    let sink = outcome.clone();
    area.connect_draw(move |_, canvas| {
        let line = PathSnapshot::from_commands(vec![
            PathCommand::Move(PathPoint::new(0.0, 10.0)?),
            PathCommand::Line(PathPoint::new(40.0, 10.0)?),
        ])?
        .flatten(FlattenOptions::default())?;
        let options = StrokeOptions {
            width: 2.0,
            ..StrokeOptions::default()
        };
        let stroke = StrokeGeometry::prepare(&line, &options)
            .map_err(|error| DrawingAreaError::Paint(format!("{error:?}")))?;
        let index = canvas.stroke_geometry(stroke, srgb(RED))?;
        sink.borrow_mut().push(format!("stroke {index}"));
        canvas.fill_rectangle(clip(0.0, 0.0, 2.0, 2.0), srgb(BLUE))?;
        sink.borrow_mut()
            .push(format!("count {}", canvas.paints().len()));
        Ok(DrawingAreaDrawControl::Continue)
    });
    let paint = area.capture(None).unwrap().draw().unwrap();
    assert_eq!(*outcome.borrow(), ["stroke 0", "count 2"]);
    let surface = scene(&paint, 40, 20);
    assert_eq!(
        pixel(&surface, 20, 9),
        RED,
        "the 2 px stroke covers rows 9 and 10"
    );
    assert_eq!(pixel(&surface, 20, 10), RED);
    assert_eq!(pixel(&surface, 20, 11), WHITE);
    assert_eq!(pixel(&surface, 1, 1), BLUE);
    let failing = allocated(40, 20);
    failing.connect_draw(|_, canvas| {
        canvas.fill_rectangle(clip(0.0, 0.0, 40.0, 20.0), srgb(RED))?;
        Err(DrawingAreaError::CallbackRejected(3))
    });
    assert!(
        matches!(
            failing.capture(None).unwrap().draw(),
            Err(DrawingAreaError::CallbackRejected(3))
        ),
        "a failing handler publishes no partial paint"
    );
}

#[test]
fn drawing_area_members_are_terminal_after_destroy_and_release_handlers() {
    let area = allocated(20, 10);
    area.widget().set_size_request(12, 6).unwrap();
    let request = area.preferred_size(WidgetLayoutAxis::Vertical).unwrap();
    assert_eq!((request.minimum, request.natural), (6, 6));
    let token = Rc::new(());
    let held = token.clone();
    let id = area.connect_draw(move |_, _| {
        let _ = &held;
        Ok(DrawingAreaDrawControl::Continue)
    });
    let before = area.snapshot();
    area.widget().destroy();
    assert_eq!(
        Rc::strong_count(&token),
        1,
        "destroy releases draw handlers"
    );
    assert!(!area.disconnect_draw(id), "nothing is left to disconnect");
    let late = Rc::new(());
    let late_held = late.clone();
    let late_id = area.connect_draw(move |_, _| {
        let _ = &late_held;
        Ok(DrawingAreaDrawControl::Continue)
    });
    assert_eq!(
        Rc::strong_count(&late),
        1,
        "a destroyed area retains no new handler"
    );
    assert!(!area.disconnect_draw(late_id));
    let snapshot = area.snapshot();
    assert!(snapshot.destroyed && snapshot.bounds.is_none());
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    area.connect_changed(move |change| sink.borrow_mut().push(change.kind));
    assert!(
        matches!(
            area.allocate(rect(0, 0, 30, 30)),
            Err(DrawingAreaError::Widget(_))
        ),
        "a destroyed area refuses allocation"
    );
    assert!(area.snapshot().bounds.is_none());
    assert!(
        area.set_window_policy(DrawingAreaWindowPolicy::ParentWindow)
            .is_err()
    );
    area.set_direction(WidgetLayoutDirection::RightToLeft);
    assert_eq!(
        area.snapshot().direction,
        before.direction,
        "direction is kept"
    );
    area.queue_draw();
    assert!(
        changes.borrow().is_empty(),
        "a destroyed area emits no change"
    );
    assert!(matches!(
        area.capture(None),
        Err(DrawingAreaError::Widget(_))
    ));
}
