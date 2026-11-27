//! Module: hex_toolkit.tests.verify_hex.h06b.gadgets
//! Purpose: Prove scrollbar, scale, expander, spinner and level-bar paint captures, their
//! intrinsic clips and their independence from the source widget's later life.
//! Created: 2026-11-24
//! Architecture: Real gadget widgets resolve caller boxes into geometry, are captured into
//! immutable WidgetPaintSnapshots and painted with distinct state palettes; scenes render on
//! the CPU with center coverage, so expected pixels follow from the resolved rectangles.

use crate::hex_h06b_support::{
    BLACK, BLUE, GRAY, GREEN, RED, WHITE, YELLOW, count, dejavu, dims, identity_scale, palette,
    pixel, raster, raster_batch, rect, render, srgb, state_style, uniform_style,
};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::expander::{Expander, ExpanderArrowMetrics, ExpanderError, ExpanderRequest};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::level_bar::{LevelBar, LevelBarLayoutMetrics, LevelBarMode};
use hex_toolkit::scale::{Scale, ScaleLayoutInput, ScaleLayoutMetrics, ScaleSize};
use hex_toolkit::scrollbar::{
    Scrollbar, ScrollbarError, ScrollbarLayoutInput, ScrollbarLayoutMetrics,
};
use hex_toolkit::spinner::{Spinner, SpinnerError, SpinnerInsets, SpinnerLayoutMetrics};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::VectorClipRect;
use hex_toolkit::vector_transform::VectorTransform;
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_paint::{WidgetPaintBatch, WidgetPaintError, WidgetPaintSnapshot};

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

/// normal: gray trough, black border, blue thumb; disabled: yellow body with red arrows;
/// active: green fill level.
fn gadget_style() -> hex_toolkit::widget_paint::WidgetPaintStyle {
    state_style(
        [
            palette(GRAY, BLACK, BLUE),
            palette(YELLOW, BLACK, RED),
            palette(GREEN, BLACK, BLUE),
            palette(GREEN, BLACK, RED),
        ],
        0,
    )
}

fn request(minimum: u32) -> RequestedSize {
    RequestedSize::new(minimum, minimum).unwrap()
}

/// 100x10 horizontal scrollbar at y=5: A stepper at x 0..10, D stepper at 90..100, trough
/// between; a 20 px cross-axis slider overflows the 10 px trough by 5 px on each side.
fn scrollbar_input() -> ScrollbarLayoutInput {
    ScrollbarLayoutInput {
        widget: rect(0, 5, 100, 10),
        contents_margin: rect(0, 5, 100, 10),
        trough: rect(10, 5, 80, 10),
        steppers: [
            Some(rect(0, 5, 10, 10)),
            None,
            None,
            Some(rect(90, 5, 10, 10)),
        ],
    }
}

fn scrollbar_metrics() -> ScrollbarLayoutMetrics {
    ScrollbarLayoutMetrics {
        slider: BoxMeasurement {
            horizontal: request(4),
            vertical: request(20),
        },
    }
}

fn shown_scrollbar(value: f64) -> Scrollbar {
    let adjustment = Adjustment::new(value, 0.0, 100.0, 1.0, 10.0, 25.0).unwrap();
    let scrollbar = Scrollbar::new(BoxOrientation::Horizontal, Some(adjustment)).unwrap();
    scrollbar.widget().set_visible(true).unwrap();
    scrollbar
}

#[test]
fn scrollbar_paints_proportional_thumb_clipped_to_trough_and_endpoint_disabled_steppers() {
    let scrollbar = shown_scrollbar(0.0);
    let snapshot =
        WidgetPaintSnapshot::capture_scrollbar(&scrollbar, scrollbar_input(), scrollbar_metrics())
            .unwrap();
    let geometry = snapshot
        .scrollbar()
        .expect("visible captures keep geometry")
        .geometry;
    assert_eq!(geometry.trough, rect(10, 5, 80, 10));
    assert_eq!(
        geometry.thumb,
        rect(10, 0, 20, 20),
        "page 25 of 100 over 80 px; the 20 px slider centers on the 10 px trough"
    );
    let stepper = |index: usize| geometry.steppers[index].expect("A/D stepper");
    assert!(
        !stepper(0).sensitive,
        "the backward stepper is off at the lower end"
    );
    assert!(stepper(3).sensitive);
    let paint = snapshot
        .clone()
        .paint(dejavu(), gadget_style(), flat())
        .unwrap();
    let clips = paint.clips().expect("intrinsic clips");
    assert_eq!(
        clips.len(),
        paint.fills().len(),
        "one intrinsic clip per fill"
    );
    let surface = raster(&paint, 100, 20);
    assert_eq!(
        pixel(&surface, 15, 2),
        WHITE,
        "the thumb is clipped above the trough"
    );
    assert_eq!(pixel(&surface, 15, 7), BLUE, "thumb inside the trough");
    assert_eq!(pixel(&surface, 29, 10), BLUE);
    assert_eq!(pixel(&surface, 30, 10), GRAY, "trough after the thumb");
    assert_eq!(pixel(&surface, 15, 17), WHITE, "and clipped below");
    assert_eq!(pixel(&surface, 1, 6), YELLOW, "disabled stepper body");
    assert_eq!(pixel(&surface, 5, 10), RED, "disabled arrow");
    assert_eq!(pixel(&surface, 98, 6), GRAY, "enabled stepper body");
    assert_eq!(pixel(&surface, 95, 10), BLUE, "enabled arrow");
    scrollbar.set_value(75.0).unwrap();
    let end =
        WidgetPaintSnapshot::capture_scrollbar(&scrollbar, scrollbar_input(), scrollbar_metrics())
            .unwrap();
    let geometry = end.scrollbar().unwrap().geometry;
    assert_eq!(
        geometry.thumb,
        rect(70, 0, 20, 20),
        "the thumb reaches the trough end"
    );
    assert!(geometry.steppers[0].unwrap().sensitive);
    assert!(!geometry.steppers[3].unwrap().sensitive);
    let ended = raster(
        &end.paint(dejavu(), gadget_style(), flat()).unwrap(),
        100,
        20,
    );
    assert_eq!(
        pixel(&ended, 95, 10),
        RED,
        "the forward arrow is now disabled"
    );
    assert_eq!(pixel(&ended, 5, 10), BLUE);
    scrollbar.widget().destroy();
    let late = raster(
        &snapshot.paint(dejavu(), gadget_style(), flat()).unwrap(),
        100,
        20,
    );
    assert_eq!(
        late.pixels(),
        surface.pixels(),
        "captures own their geometry"
    );
    let after =
        WidgetPaintSnapshot::capture_scrollbar(&scrollbar, scrollbar_input(), scrollbar_metrics())
            .unwrap();
    assert!(
        after.scrollbar().is_none(),
        "a destroyed scrollbar is not drawable"
    );
    assert!(
        after
            .paint(dejavu(), gadget_style(), flat())
            .unwrap()
            .fills()
            .is_empty()
    );
}

#[test]
fn scrollbar_capture_refuses_mismatched_boxes_and_skips_empty_or_hidden_widgets() {
    let scrollbar = shown_scrollbar(10.0);
    let mut outside = scrollbar_input();
    outside.trough = rect(10, 5, 95, 10);
    assert!(matches!(
        WidgetPaintSnapshot::capture_scrollbar(&scrollbar, outside, scrollbar_metrics()),
        Err(WidgetPaintError::Scrollbar(ScrollbarError::InvalidBoxes))
    ));
    let mut extra = scrollbar_input();
    extra.steppers[1] = Some(rect(10, 5, 10, 10));
    assert!(
        matches!(
            WidgetPaintSnapshot::capture_scrollbar(&scrollbar, extra, scrollbar_metrics()),
            Err(WidgetPaintError::Scrollbar(ScrollbarError::InvalidBoxes))
        ),
        "a stepper box must match the stepper flags"
    );
    let mut missing = scrollbar_input();
    missing.steppers[3] = None;
    assert!(
        WidgetPaintSnapshot::capture_scrollbar(&scrollbar, missing, scrollbar_metrics()).is_err()
    );
    let mut empty = scrollbar_input();
    empty.widget = rect(0, 5, 0, 10);
    let none = WidgetPaintSnapshot::capture_scrollbar(&scrollbar, empty, scrollbar_metrics())
        .expect("empty allocations capture without geometry");
    assert!(none.scrollbar().is_none());
    scrollbar.widget().set_visible(false).unwrap();
    let hidden =
        WidgetPaintSnapshot::capture_scrollbar(&scrollbar, scrollbar_input(), scrollbar_metrics())
            .unwrap();
    assert!(hidden.scrollbar().is_none());
    assert!(
        hidden
            .paint(dejavu(), gadget_style(), flat())
            .unwrap()
            .fills()
            .is_empty()
    );
}

#[test]
fn scrollbar_intrinsic_clips_survive_cloning_external_clips_and_batch_transforms() {
    let scrollbar = shown_scrollbar(0.0);
    let snapshot =
        WidgetPaintSnapshot::capture_scrollbar(&scrollbar, scrollbar_input(), scrollbar_metrics())
            .unwrap();
    let paint = snapshot
        .clone()
        .paint(dejavu(), gadget_style(), flat())
        .unwrap();
    let copy = snapshot.paint(dejavu(), gadget_style(), flat()).unwrap();
    assert_eq!(
        copy.clips(),
        paint.clips(),
        "cloned captures keep clip order and cardinality"
    );
    assert_eq!(copy.fills().len(), paint.fills().len());
    let external = paint
        .prepare_scene_clipped(
            dims(100, 20),
            srgb(WHITE),
            identity_scale(),
            RgbProfile::Srgb,
            crate::hex_h06b_support::coverage(),
            VectorClipRect::new(0.0, 0.0, 20.0, 20.0).unwrap(),
        )
        .unwrap();
    let surface = render(&external);
    assert_eq!(pixel(&surface, 15, 7), BLUE);
    assert_eq!(
        pixel(&surface, 15, 2),
        WHITE,
        "intrinsic and external clips intersect"
    );
    assert_eq!(pixel(&surface, 25, 7), WHITE, "outside the external clip");
    let mut batch = WidgetPaintBatch::new();
    batch
        .append_transformed_clipped(
            &paint,
            VectorTransform::translation(0.0, 3.0).unwrap(),
            VectorClipRect::new(0.0, 0.0, 100.0, 20.0).unwrap(),
        )
        .unwrap();
    assert_eq!(batch.clips().len(), paint.fills().len());
    let moved = raster_batch(&batch, 100, 20);
    assert_eq!(
        pixel(&moved, 15, 7),
        WHITE,
        "the trough clip moved down with the paths"
    );
    assert_eq!(pixel(&moved, 15, 9), BLUE);
    assert_eq!(
        pixel(&moved, 15, 17),
        BLUE,
        "row 17 lies inside the moved trough 8..18"
    );
    assert_eq!(pixel(&moved, 15, 18), WHITE);
    scrollbar.widget().destroy();
    assert_eq!(
        raster_batch(&batch, 100, 20).pixels(),
        moved.pixels(),
        "batches own their paint after the source is destroyed"
    );
}

fn scale_metrics() -> ScaleLayoutMetrics {
    ScaleLayoutMetrics {
        slider: ScaleSize {
            width: 10,
            height: 20,
        },
        value: ScaleSize::default(),
        highlight_minimum_length: 0,
        mark_separation: 0,
        marks: Vec::new(),
        marks_insets: Default::default(),
    }
}

fn scale_input() -> ScaleLayoutInput {
    ScaleLayoutInput {
        widget_bounds: rect(0, 0, 100, 20),
        range_margin: rect(0, 0, 100, 20),
        contents_margin: rect(0, 0, 100, 20),
        trough_content: rect(0, 8, 100, 4),
    }
}

#[test]
fn scale_captures_freeze_trough_highlight_and_slider_and_reject_outside_geometry() {
    let adjustment = Adjustment::new(50.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    let scale = Scale::new(BoxOrientation::Horizontal, Some(adjustment)).unwrap();
    scale.widget().set_visible(true).unwrap();
    scale.set_draw_value(false).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_scale(&scale, scale_input(), &scale_metrics())
        .expect("scale captures");
    let captured = snapshot.scale().expect("scale snapshot");
    assert_eq!(captured.presentation.value_text, None, "draw-value off");
    let geometry = captured.geometry.clone();
    assert_eq!(geometry.trough, rect(0, 8, 100, 4));
    let slider = geometry.slider.expect("a slider for an open interval");
    assert_eq!(
        (slider.x(), slider.width()),
        (45, 10),
        "value 50 centers the slider"
    );
    let highlight = geometry
        .highlight
        .expect("has-origin highlights from the start");
    assert_eq!(highlight.x(), 0);
    let style = uniform_style(GRAY, BLACK, BLUE, 0);
    let mut style = style;
    style.active = palette(GREEN, BLACK, BLUE);
    let paint = snapshot.clone().paint(dejavu(), style, flat()).unwrap();
    let surface = raster(&paint, 100, 20);
    assert_eq!(pixel(&surface, 80, 9), GRAY, "trough after the slider");
    assert_eq!(pixel(&surface, 10, 9), GREEN, "origin highlight");
    assert_eq!(
        pixel(&surface, 50, 1),
        GREEN,
        "slider uses the selected palette"
    );
    assert_eq!(pixel(&surface, 80, 1), WHITE);
    scale.set_value(0.0).unwrap();
    scale.widget().destroy();
    let late = raster(&snapshot.paint(dejavu(), style, flat()).unwrap(), 100, 20);
    assert_eq!(
        late.pixels(),
        surface.pixels(),
        "the capture keeps value 50"
    );
    let fresh = Scale::new(
        BoxOrientation::Horizontal,
        Some(Adjustment::new(50.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap()),
    )
    .unwrap();
    fresh.widget().set_visible(true).unwrap();
    fresh.set_draw_value(false).unwrap();
    let mut narrow = scale_input();
    narrow.widget_bounds = rect(0, 0, 100, 10);
    narrow.range_margin = rect(0, 0, 100, 10);
    narrow.contents_margin = rect(0, 0, 100, 10);
    narrow.trough_content = rect(0, 4, 100, 2);
    let outside = WidgetPaintSnapshot::capture_scale(&fresh, narrow, &scale_metrics());
    match outside {
        Ok(snapshot) => assert!(
            matches!(
                snapshot.paint(dejavu(), style, flat()),
                Err(WidgetPaintError::TextOutsideBounds)
            ),
            "a slider taller than the widget rejects the whole paint"
        ),
        Err(error) => panic!("outside slider geometry captures and refuses at paint: {error:?}"),
    }
}

/// Expander without a label child: the title holds only the 10x10 arrow.
fn expander_geometry(expander: &Expander) -> hex_toolkit::expander::ExpanderGeometry {
    let arrow = ExpanderRequest::new(10, 10, None, false).unwrap();
    expander
        .allocate(
            rect(0, 0, 40, 20),
            ExpanderArrowMetrics {
                horizontal: arrow,
                vertical: arrow,
            },
            &mut |_| Err(ExpanderError::InvalidRequest),
        )
        .expect("childless expanders allocate without providers")
}

#[test]
fn expander_captures_freeze_disclosure_triangle_inside_the_title_clip() {
    let expander = Expander::new(None).unwrap();
    expander.widget().set_visible(true).unwrap();
    let collapsed = expander_geometry(&expander);
    assert!(!collapsed.expanded);
    assert_eq!(collapsed.arrow.width(), 10);
    let snapshot = WidgetPaintSnapshot::capture_expander(&expander, &collapsed).unwrap();
    assert_eq!(snapshot.expander(), Some(collapsed));
    assert!(!snapshot.is_active());
    let style = state_style(
        [
            palette(GRAY, BLACK, BLUE),
            palette(YELLOW, BLACK, RED),
            palette(GREEN, BLACK, BLUE),
            palette(GREEN, BLACK, RED),
        ],
        0,
    );
    let paint = snapshot.clone().paint(dejavu(), style, flat()).unwrap();
    assert_eq!(
        paint.fills().len(),
        2,
        "box and triangle, at most three fills"
    );
    let clips = paint.clips().unwrap();
    let title = VectorClipRect::from_rect(collapsed.title).unwrap();
    assert_eq!(
        clips[1],
        Some(title.intersection(VectorClipRect::from_rect(rect(0, 0, 40, 20)).unwrap()))
    );
    let surface = raster(&paint, 40, 20);
    let arrow = collapsed.arrow;
    let center = (arrow.x() as u32 + 3, arrow.y() as u32 + 5);
    assert_eq!(
        pixel(&surface, center.0, center.1),
        BLUE,
        "right-pointing triangle"
    );
    assert_eq!(
        pixel(&surface, 39, 19),
        GRAY,
        "the box fills the whole allocation"
    );
    expander.set_expanded(true).unwrap();
    let open = expander_geometry(&expander);
    assert!(open.expanded);
    let opened = WidgetPaintSnapshot::capture_expander(&expander, &open).unwrap();
    assert!(opened.is_active());
    let surface = raster(&opened.paint(dejavu(), style, flat()).unwrap(), 40, 20);
    assert_eq!(
        pixel(&surface, 39, 19),
        GREEN,
        "expanded uses the active palette"
    );
    assert_eq!(
        pixel(&surface, arrow.x() as u32 + 5, arrow.y() as u32 + 2),
        BLUE,
        "the downward triangle is widest at the top"
    );
    expander.widget().destroy();
    let late = raster(&snapshot.paint(dejavu(), style, flat()).unwrap(), 40, 20);
    assert_eq!(
        pixel(&late, 39, 19),
        GRAY,
        "the collapsed capture is unchanged"
    );
    let after = WidgetPaintSnapshot::capture_expander(&expander, &collapsed).unwrap();
    assert!(
        after
            .paint(dejavu(), style, flat())
            .unwrap()
            .fills()
            .is_empty(),
        "a destroyed expander paints nothing"
    );
}

#[test]
fn spinner_spokes_fade_by_index_and_stop_or_destroy_ends_activity() {
    let spinner = Spinner::new();
    spinner.widget().set_visible(true).unwrap();
    let stopped = spinner
        .allocate(rect(0, 0, 16, 16), SpinnerLayoutMetrics::unstyled())
        .unwrap();
    assert!(!stopped.drawable, "a stopped spinner draws nothing");
    let idle = WidgetPaintSnapshot::capture_spinner(&spinner, &stopped).unwrap();
    assert!(
        idle.paint(dejavu(), gadget_style(), flat())
            .unwrap()
            .fills()
            .is_empty()
    );
    spinner.start().unwrap();
    let running = spinner
        .allocate(rect(0, 0, 16, 16), SpinnerLayoutMetrics::unstyled())
        .unwrap();
    assert!(running.drawable && running.snapshot.running);
    let snapshot = WidgetPaintSnapshot::capture_spinner(&spinner, &running).unwrap();
    assert_eq!(snapshot.spinner(), Some(running));
    assert!(snapshot.is_active(), "running captures are active");
    let paint = snapshot
        .clone()
        .paint(dejavu(), gadget_style(), flat())
        .unwrap();
    assert_eq!(
        paint.fills().len(),
        hex_toolkit::spinner::SPINNER_SPOKE_COUNT
    );
    for (index, fill) in paint.fills().iter().enumerate() {
        let expected = 1.0 - index as f64 / hex_toolkit::spinner::SPINNER_SPOKE_COUNT as f64;
        assert!(
            (fill.color.alpha() - expected).abs() < 1e-9,
            "spoke {index} alpha {}",
            fill.color.alpha()
        );
        assert_eq!(
            fill.color.channels(),
            srgb(BLUE).channels(),
            "foreground profile"
        );
    }
    let clip = Some(VectorClipRect::from_rect(rect(0, 0, 16, 16)).unwrap());
    assert!(paint.clips().unwrap().iter().all(|entry| *entry == clip));
    let surface = raster(&paint, 16, 16);
    assert!(count(&surface, WHITE) < 16 * 16, "spokes are drawn");
    let mut batch = WidgetPaintBatch::new();
    batch.append(&paint).unwrap();
    assert_eq!(batch.paints().len(), paint.fills().len());
    spinner.widget().set_sensitive(false).unwrap();
    let disabled = WidgetPaintSnapshot::capture_spinner(
        &spinner,
        &spinner
            .allocate(rect(0, 0, 16, 16), SpinnerLayoutMetrics::unstyled())
            .unwrap(),
    )
    .unwrap()
    .paint(dejavu(), gadget_style(), flat())
    .unwrap();
    assert_eq!(disabled.fills()[0].color.channels(), srgb(RED).channels());
    let mut tight = SpinnerLayoutMetrics::unstyled();
    tight.insets = SpinnerInsets {
        left: 10,
        right: 10,
        top: 0,
        bottom: 0,
    };
    assert!(matches!(
        spinner.allocate(rect(0, 0, 16, 16), tight),
        Err(SpinnerError::InsetsDoNotFit)
    ));
    spinner.stop().unwrap();
    assert!(
        !spinner
            .allocate(rect(0, 0, 16, 16), SpinnerLayoutMetrics::unstyled())
            .unwrap()
            .drawable
    );
    spinner.widget().destroy();
    assert!(matches!(
        spinner.allocate(rect(0, 0, 16, 16), SpinnerLayoutMetrics::unstyled()),
        Err(SpinnerError::Widget(WidgetError::Destroyed))
    ));
    assert_eq!(
        snapshot
            .paint(dejavu(), gadget_style(), flat())
            .unwrap()
            .fills()
            .len(),
        hex_toolkit::spinner::SPINNER_SPOKE_COUNT,
        "the running capture outlives stop and destroy"
    );
}

#[test]
fn level_bar_blocks_take_node_colors_in_source_order_and_refuse_partial_palettes() {
    let bar = LevelBar::new();
    bar.widget().set_visible(true).unwrap();
    bar.set_value(0.5).unwrap();
    let metrics = LevelBarLayoutMetrics::unstyled(&bar);
    let geometry = bar.allocate(rect(0, 0, 20, 4), &metrics).unwrap();
    assert_eq!(geometry.node_count, 2);
    assert_eq!(geometry.blocks.len(), 2);
    assert_eq!(geometry.blocks[1].bounds, rect(0, 0, 10, 4), "half filled");
    assert!(geometry.blocks[1].filled);
    let snapshot = WidgetPaintSnapshot::capture_level_bar(&bar, &geometry).unwrap();
    let colors = [srgb(BLUE), srgb(GRAY)];
    let paint = snapshot.clone().paint_level_bar(&colors, flat()).unwrap();
    assert_eq!(paint.fills().len(), 2);
    let surface = raster(&paint, 20, 4);
    assert_eq!(
        pixel(&surface, 9, 2),
        BLUE,
        "the filled node 0 paints above the trough"
    );
    assert_eq!(pixel(&surface, 10, 2), GRAY, "the empty node 1");
    assert!(matches!(
        snapshot.clone().paint_level_bar(&colors[..1], flat()),
        Err(WidgetPaintError::LevelBarNodeColors)
    ));
    let mut roles = uniform_style(GRAY, BLACK, BLACK, 0);
    roles.active = palette(GREEN, BLACK, BLACK);
    let by_role = raster(
        &snapshot.clone().paint(dejavu(), roles, flat()).unwrap(),
        20,
        4,
    );
    assert_eq!(
        pixel(&by_role, 0, 0),
        GREEN,
        "filled role uses the active background"
    );
    assert_eq!(pixel(&by_role, 19, 0), GRAY);
    bar.set_value(0.0).unwrap();
    let empty = bar.allocate(rect(0, 0, 20, 4), &metrics).unwrap();
    assert_eq!(empty.blocks.len(), 1, "zero suppresses the fill node");
    assert_eq!(empty.node_count, 2, "but colors still cover both nodes");
    let empty_paint = WidgetPaintSnapshot::capture_level_bar(&bar, &empty).unwrap();
    assert!(
        empty_paint
            .clone()
            .paint_level_bar(&colors[..1], flat())
            .is_err()
    );
    assert_eq!(
        empty_paint
            .paint_level_bar(&colors, flat())
            .unwrap()
            .fills()
            .len(),
        1
    );
    let discrete = LevelBar::new_for_interval(0.0, 5.0).unwrap();
    discrete.widget().set_visible(true).unwrap();
    discrete.set_mode(LevelBarMode::Discrete).unwrap();
    discrete.set_value(2.0).unwrap();
    let blocks = discrete
        .allocate(
            rect(0, 0, 20, 4),
            &LevelBarLayoutMetrics::unstyled(&discrete),
        )
        .unwrap();
    assert_eq!(blocks.node_count, 5);
    let filled: Vec<bool> = blocks.blocks.iter().map(|block| block.filled).collect();
    assert_eq!(filled, [true, true, false, false, false]);
    assert_eq!(blocks.blocks[2].bounds, rect(8, 0, 4, 4));
    bar.widget().destroy();
    let late = raster(&snapshot.paint_level_bar(&colors, flat()).unwrap(), 20, 4);
    assert_eq!(late.pixels(), surface.pixels(), "captures outlive the bar");
    assert!(matches!(
        WidgetPaintSnapshot::capture_spinner(&Spinner::new(), &{
            let spinner = Spinner::new();
            spinner
                .allocate(rect(0, 0, 4, 4), SpinnerLayoutMetrics::unstyled())
                .unwrap()
        })
        .unwrap()
        .paint_level_bar(&colors, flat()),
        Err(WidgetPaintError::ExpectedLevelBar)
    ));
}
