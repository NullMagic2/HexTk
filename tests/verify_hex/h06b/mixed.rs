//! Module: hex_toolkit.tests.verify_hex.h06b.mixed
//! Purpose: Prove CSS linear background insertion, mixed solid/gradient paint batches and
//! scale value and mark captions through the shared paint pipeline.
//! Created: 2026-11-24
//! Architecture: Stylesheets resolve a computed style whose linear background is inserted into
//! real Button, ToggleButton, Entry and SpinButton paint; mixed batches keep every ordered
//! paint, move gradients with their paths and refuse partial solid extraction. Scenes render
//! on the CPU, so gradient ends and inserted layers are asserted per pixel.

use crate::hex_h06b_support::{
    BLACK, BLUE, GRAY, GREEN, RED, WHITE, count, coverage, dejavu, dims, identity_scale, palette,
    pixel, raster, raster_batch, rect, render, srgb, text_style, uniform_style,
};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::{CssNode, CssState, CssStylesheet, resolve_css};
use hex_toolkit::entry::Entry;
use hex_toolkit::scale::{
    Scale, ScaleLayoutInput, ScaleLayoutMetrics, ScaleMarkMetrics, ScalePosition, ScaleSize,
};
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::text_run::{TextShapeDirection, TextShapingConfig};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::{VectorClipRect, VectorPaint};
use hex_toolkit::vector_transform::VectorTransform;
use hex_toolkit::widget::{Button, Label, ToggleButton};
use hex_toolkit::widget_paint::{
    WidgetLabelSelectionPolicy, WidgetPaintBatch, WidgetPaintError, WidgetPaintPadding,
    WidgetPaintSnapshot,
};

const APPLICATION: u32 = 600;
const GRADIENT: &str = "* { background-color: #00ff00; background-image: linear-gradient(to right, #ff0000, #0000ff); }";

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn computed(name: &str) -> hex_toolkit::css::CssComputedStyle {
    let sheet = CssStylesheet::parse(GRADIENT, APPLICATION).unwrap();
    let node = CssNode::new(name, None, &[], CssState::default()).unwrap();
    resolve_css(&[&sheet], &[node]).unwrap()
}

fn reddish(pixel: RgbaPixel) -> bool {
    pixel.red > 200 && pixel.blue < 60 && pixel.green == 0
}

fn bluish(pixel: RgbaPixel) -> bool {
    pixel.blue > 200 && pixel.red < 60 && pixel.green == 0
}

fn shown_button(x: i64) -> hex_toolkit::widget_paint::WidgetPaint {
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    WidgetPaintSnapshot::capture_button(&button, rect(x, 0, 40, 4))
        .unwrap()
        .paint(dejavu(), uniform_style(GREEN, GREEN, GREEN, 0), flat())
        .unwrap()
}

#[test]
fn css_backgrounds_insert_above_the_box_color_for_supported_kinds_only() {
    let style = computed("button");
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let toggle = ToggleButton::new("");
    toggle.widget().set_visible(true).unwrap();
    let entry = Entry::new("").unwrap();
    entry.widget().set_visible(true).unwrap();
    let spin = SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    spin.widget().set_visible(true).unwrap();
    let bounds = rect(0, 0, 40, 4);
    let captures = [
        (
            "button",
            WidgetPaintSnapshot::capture_button(&button, bounds).unwrap(),
        ),
        (
            "toggle",
            WidgetPaintSnapshot::capture_toggle(&toggle, bounds).unwrap(),
        ),
        (
            "entry",
            WidgetPaintSnapshot::capture_entry(&entry, bounds).unwrap(),
        ),
        (
            "spin",
            WidgetPaintSnapshot::capture_spin(&spin, bounds).unwrap(),
        ),
    ];
    let solid = uniform_style(GREEN, BLACK, BLACK, 0);
    for (name, snapshot) in captures {
        let paint = if snapshot.entry().is_some() {
            snapshot
                .paint_entry(dejavu(), solid, flat(), srgb(GRAY))
                .unwrap()
        } else {
            snapshot.paint(dejavu(), solid, flat()).unwrap()
        };
        let fills = paint.fills().len();
        let mixed = paint.with_background_image(Some(&style)).unwrap();
        assert_eq!(mixed.paints().len(), fills + 1, "{name}: one layer");
        assert_eq!(
            mixed.image_fill,
            Some(1),
            "{name}: right above the box color"
        );
        assert_eq!(mixed.original_fill_indices[0], 0, "{name}");
        assert!(
            matches!(mixed.paints()[1].fill.paint, VectorPaint::LinearGradient(_)),
            "{name}"
        );
        let scene = mixed
            .prepare_scene(
                dims(40, 4),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
            )
            .unwrap();
        let surface = render(&scene);
        assert!(
            reddish(pixel(&surface, 0, 2)),
            "{name}: {:?}",
            pixel(&surface, 0, 2)
        );
        assert!(
            bluish(pixel(&surface, 39, 2)),
            "{name}: {:?}",
            pixel(&surface, 39, 2)
        );
        assert_eq!(
            count(&surface, GREEN),
            0,
            "{name}: the image covers the color"
        );
    }
    let label = Label::new("");
    label.widget().set_visible(true).unwrap();
    let refused = WidgetPaintSnapshot::capture_label(&label, bounds)
        .unwrap()
        .paint(dejavu(), solid, flat())
        .unwrap()
        .with_background_image(Some(&style));
    assert!(matches!(
        refused,
        Err(WidgetPaintError::BackgroundImageUnsupported)
    ));
    let hidden = Button::new("");
    let concealed = WidgetPaintSnapshot::capture_button(&hidden, bounds)
        .unwrap()
        .paint(dejavu(), solid, flat())
        .unwrap()
        .with_background_image(Some(&style))
        .unwrap();
    assert!(concealed.paints().is_empty() && concealed.image_fill.is_none());
}

#[test]
fn entry_backgrounds_keep_border_progress_and_selection_order_and_linear_samples() {
    let entry = Entry::new("ll").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.editable().select_region(0, Some(1));
    let mut style = uniform_style(GREEN, BLACK, BLACK, 1);
    style.font_size = crate::hex_h06b_support::TEXT_SIZE;
    let paint = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 60, 44))
        .unwrap()
        .paint_entry_with_selection(
            dejavu(),
            style,
            flat(),
            srgb(GRAY),
            WidgetLabelSelectionPolicy::BackgroundAndForeground {
                background: srgb(BLUE),
                foreground: srgb(RED),
            },
        )
        .unwrap();
    assert!(paint.requires_linear_samples());
    let original: Vec<_> = paint.fills().iter().map(|fill| fill.color).collect();
    let mixed = paint
        .with_background_image(Some(&computed("entry")))
        .unwrap();
    assert!(
        mixed.requires_linear_samples(),
        "the selected foreground still needs it"
    );
    assert_eq!(mixed.image_fill, Some(1));
    let indices = &mixed.original_fill_indices;
    assert_eq!(indices.len(), original.len());
    assert_eq!(indices[0], 0);
    assert!(
        indices[1..]
            .iter()
            .zip(1..)
            .all(|(index, source)| *index == source + 1),
        "every later fill shifts by the one inserted layer"
    );
    for (source, index) in indices.iter().enumerate() {
        assert!(
            matches!(mixed.paints()[*index].fill.paint, VectorPaint::Solid(color) if color == original[source]),
            "fill {source} keeps its color"
        );
    }
    let scene = mixed
        .prepare_scene(
            dims(60, 44),
            srgb(WHITE),
            identity_scale(),
            RgbProfile::Srgb,
            coverage(),
        )
        .unwrap();
    let surface = render(&scene);
    assert_eq!(
        pixel(&surface, 0, 0),
        BLACK,
        "the border stays above the image"
    );
    assert_eq!(
        pixel(&surface, 3, 20),
        BLUE,
        "the selection stays above the image"
    );
    assert!(
        bluish(pixel(&surface, 58, 2)),
        "{:?}",
        pixel(&surface, 58, 2)
    );
    assert!(count(&surface, RED) > 0, "selected glyph ink");
    assert!(matches!(
        mixed.prepare_scene_with_compositing(
            dims(60, 44),
            srgb(WHITE),
            identity_scale(),
            RgbProfile::Srgb,
            coverage(),
            hex_toolkit::vector_render::VectorCompositing::QuantizedLayers,
        ),
        Err(WidgetPaintError::LinearSamplesRequired)
    ));
}

#[test]
fn mixed_batches_move_gradients_with_paths_and_refuse_solid_extraction() {
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let background = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 40, 4))
        .unwrap()
        .paint(dejavu(), uniform_style(GREEN, GREEN, GREEN, 0), flat())
        .unwrap()
        .with_background_image(Some(&computed("button")))
        .unwrap();
    button.widget().destroy();
    let solid = shown_button(60);
    let mut batch = WidgetPaintBatch::new();
    batch.append(&solid).unwrap();
    assert_eq!(
        batch.fills().unwrap().len(),
        1,
        "all-solid inventories list"
    );
    batch
        .append_background_transformed_clipped(
            &background,
            VectorTransform::translation(10.0, 0.0).unwrap(),
            VectorClipRect::new(0.0, 0.0, 45.0, 4.0).unwrap(),
        )
        .unwrap();
    assert_eq!(batch.paints().len(), 1 + background.paints().len());
    assert_eq!(batch.clips().len(), batch.paints().len());
    assert!(matches!(
        batch.fills(),
        Err(WidgetPaintError::MixedPaintInventory)
    ));
    assert!(
        matches!(batch.paints()[0].fill.paint, VectorPaint::Solid(color) if color == srgb(GREEN)),
        "earlier paint keeps its place"
    );
    let surface = raster_batch(&batch, 100, 4);
    assert_eq!(pixel(&surface, 9, 2), WHITE, "nothing before the moved box");
    assert!(
        reddish(pixel(&surface, 10, 2)),
        "the gradient start moved with the path: {:?}",
        pixel(&surface, 10, 2)
    );
    assert_eq!(
        pixel(&surface, 46, 2),
        WHITE,
        "the destination clip stays at 45"
    );
    let edge = pixel(&surface, 44, 2);
    assert!(
        edge.blue > edge.red,
        "near the far end of the moved gradient: {edge:?}"
    );
    assert_eq!(pixel(&surface, 70, 2), GREEN, "the solid button");
    let before = batch.paints().len();
    let scrollbar_like = {
        let separator = hex_toolkit::separator::Separator::new(BoxOrientation::Horizontal);
        separator.widget().set_visible(true).unwrap();
        let progress = hex_toolkit::progress_bar::ProgressBar::new();
        progress.widget().set_visible(true).unwrap();
        progress.set_fraction(0.5).unwrap();
        drop(separator);
        WidgetPaintSnapshot::capture_progress_bar(
            &progress,
            rect(0, 0, 162, 20),
            hex_toolkit::progress_bar::ProgressBarLayoutMetrics::legacy(BoxOrientation::Horizontal),
        )
        .unwrap()
        .paint(dejavu(), uniform_style(RED, BLACK, BLACK, 1), flat())
        .unwrap()
    };
    let has_clips = scrollbar_like
        .clips()
        .is_some_and(|clips| clips.iter().any(Option::is_some));
    let rotated = batch.append_transformed_clipped(
        &scrollbar_like,
        VectorTransform::rotation(0.3).unwrap(),
        VectorClipRect::new(0.0, 0.0, 100.0, 4.0).unwrap(),
    );
    if has_clips {
        assert!(rotated.is_err(), "intrinsic clips cannot rotate");
    }
    if rotated.is_err() {
        assert_eq!(
            batch.paints().len(),
            before,
            "a refused append publishes nothing"
        );
        assert_eq!(raster_batch(&batch, 100, 4).pixels(), surface.pixels());
    }
    let mut copy = WidgetPaintBatch::new();
    copy.append_background_clipped(
        &background,
        VectorClipRect::new(0.0, 0.0, 20.0, 4.0).unwrap(),
    )
    .unwrap();
    let clipped = raster_batch(&copy, 40, 4);
    assert!(reddish(pixel(&clipped, 0, 2)));
    assert_eq!(
        pixel(&clipped, 25, 2),
        WHITE,
        "the stationary clip cuts the gradient"
    );
}

fn latin() -> TextShapingConfig {
    TextShapingConfig::new(*b"Latn")
}

#[test]
fn scale_value_and_mark_captions_paint_through_scalar_and_shaped_engines() {
    let adjustment = Adjustment::new(50.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    let scale = Scale::new(BoxOrientation::Horizontal, Some(adjustment)).unwrap();
    scale.widget().set_visible(true).unwrap();
    scale.set_value_position(ScalePosition::Top);
    let mark = scale
        .add_mark(25.0, ScalePosition::Bottom, Some("m"))
        .unwrap();
    let presentation = scale.presentation_snapshot().unwrap();
    assert_eq!(
        presentation.value_text.as_deref(),
        Some("50.0"),
        "one digit by default"
    );
    let metrics = ScaleLayoutMetrics {
        slider: ScaleSize {
            width: 10,
            height: 10,
        },
        value: ScaleSize {
            width: 40,
            height: 20,
        },
        highlight_minimum_length: 0,
        mark_separation: 0,
        marks: vec![ScaleMarkMetrics {
            id: mark,
            minimum: ScaleSize {
                width: 12,
                height: 20,
            },
            indicator: ScaleSize {
                width: 1,
                height: 4,
            },
            insets: WidgetPaintPadding::default(),
        }],
        marks_insets: Default::default(),
    };
    // The after-marks band sits below the contents box: y 60..80.
    let input = ScaleLayoutInput {
        widget_bounds: rect(0, 0, 100, 80),
        range_margin: rect(0, 0, 100, 80),
        contents_margin: rect(0, 20, 100, 40),
        trough_content: rect(0, 24, 100, 2),
    };
    let short = ScaleLayoutInput {
        widget_bounds: rect(0, 0, 100, 60),
        range_margin: rect(0, 0, 100, 60),
        ..input
    };
    let overflowing = WidgetPaintSnapshot::capture_scale(&scale, short, &metrics).unwrap();
    assert_eq!(
        overflowing.scale().unwrap().geometry.marks[0].bounds,
        rect(19, 60, 12, 20),
        "source mark geometry may leave the widget"
    );
    let snapshot = match WidgetPaintSnapshot::capture_scale(&scale, input, &metrics) {
        Ok(snapshot) => snapshot,
        Err(error) => panic!("scale captures: {error:?}"),
    };
    let geometry = snapshot.scale().unwrap().geometry.clone();
    let value = geometry.value_label.expect("draw-value");
    assert_eq!(
        value,
        rect(30, 0, 40, 20),
        "centered on the slider at the top"
    );
    assert_eq!(geometry.marks.len(), 1);
    let mark_label = geometry.marks[0].label.expect("labelled mark");
    let mut style = uniform_style(GRAY, BLACK, BLUE, 0);
    style.active = palette(GREEN, BLACK, BLUE);
    style.font_size = 10.0;
    let scalar = snapshot
        .clone()
        .paint(dejavu(), style, flat())
        .unwrap_or_else(|error| panic!("{error:?} {geometry:?}"));
    let layout = scalar.text_layout().expect("the value label layout");
    assert_eq!(layout.text(), "50.0");
    let surface = raster(&scalar, 100, 80);
    let ink_in = |rect: hex_toolkit::geometry::PixelRect,
                  surface: &hex_toolkit::surface::CpuSurface| {
        (rect.y() as u32..rect.bottom() as u32)
            .flat_map(|y| (rect.x() as u32..rect.right() as u32).map(move |x| (x, y)))
            .filter(|(x, y)| pixel(surface, *x, *y) == BLUE)
            .count()
    };
    assert!(ink_in(value, &surface) > 0, "value caption ink");
    assert!(ink_in(mark_label, &surface) > 0, "mark caption ink");
    let indicator = geometry.marks[0].indicator;
    assert_eq!(
        pixel(&surface, indicator.x() as u32, indicator.y() as u32),
        BLACK,
        "ticks use the normal border color"
    );
    let shaped = snapshot
        .clone()
        .paint_shaped(
            dejavu(),
            style,
            flat(),
            TextShapeDirection::LeftToRight,
            &latin(),
        )
        .unwrap();
    assert!(
        shaped.text_layout().is_none(),
        "no scalar layout substitutes the shaped one"
    );
    assert_eq!(shaped.shaped_text_run().map(|run| run.text()), Some("50.0"));
    let shaped_surface = raster(&shaped, 100, 80);
    assert!(ink_in(value, &shaped_surface) > 0 && ink_in(mark_label, &shaped_surface) > 0);
    assert!(
        matches!(
            overflowing.paint(dejavu(), style, flat()),
            Err(WidgetPaintError::TextOutsideBounds)
        ),
        "overflowing mark geometry is rejected, not clipped"
    );
    let mut big = style;
    big.font_size = 40.0;
    assert!(
        matches!(
            snapshot.clone().paint(dejavu(), big, flat()),
            Err(WidgetPaintError::TextOutsideBounds)
        ),
        "captions that overflow their gadget reject the whole paint"
    );
    scale.set_value(0.0).unwrap();
    scale.widget().destroy();
    assert_eq!(
        raster(&snapshot.paint(dejavu(), style, flat()).unwrap(), 100, 80).pixels(),
        surface.pixels(),
        "captures keep the formatted value"
    );
    let _ = text_style;
}
