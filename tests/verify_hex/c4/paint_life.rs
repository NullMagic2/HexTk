//! Module: hex_toolkit.tests.verify_hex.c4.paint_life
//! Purpose: Prove paint batch and clip boundaries, selection paint boundaries for Label and
//! Entry captures, and that prepared paint outlives source mutation and destroy unchanged.
//! Created: 2026-11-30
//! Architecture: Real widgets are captured, painted with explicit caller styles and rendered on
//! the CPU; sources are then mutated or destroyed and the same captures are painted again so
//! every comparison is pixel-exact. DejaVu Sans at 32 px from the shared h06b support.

use crate::hex_h06b_support::{
    BLACK, BLUE, GRAY, GREEN, RED, WHITE, count, coverage, dejavu, dims, identity_scale, pixel,
    raster, raster_batch, rect, render, srgb, text_style, uniform_style,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::entry::Entry;
use hex_toolkit::text_layout::{ShapedTextWrapMode, TextEllipsizeMode, TextUnderlineSource};
use hex_toolkit::text_run::{TextShapeDirection, TextShapingConfig};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::{MAX_VECTOR_FILL_JOBS, VectorClipRect, VectorCompositing};
use hex_toolkit::vector_transform::VectorTransform;
use hex_toolkit::widget::{Button, Label, LabelJustification};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_paint::{
    WidgetLabelSelectionPolicy, WidgetMnemonicPolicy, WidgetPaint, WidgetPaintBatch,
    WidgetPaintError, WidgetPaintSnapshot,
};

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn latin() -> TextShapingConfig {
    TextShapingConfig::new(*b"Latn")
}

fn clip(left: f64, top: f64, right: f64, bottom: f64) -> VectorClipRect {
    VectorClipRect::new(left, top, right, bottom).unwrap()
}

fn boxed(x: i64, color: hex_toolkit::surface::RgbaPixel) -> WidgetPaint {
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    WidgetPaintSnapshot::capture_button(&button, rect(x, 0, 10, 10))
        .unwrap()
        .paint(dejavu(), uniform_style(color, color, BLACK, 0), flat())
        .unwrap()
}

fn shown_label(text: &str) -> Label {
    let label = Label::new(text);
    label.widget().set_visible(true).unwrap();
    label.set_xalign(0.0).unwrap();
    label.set_yalign(0.0).unwrap();
    label
}

#[test]
fn batches_refuse_unsupported_transforms_and_capacity_without_changing_contents() {
    let red = boxed(0, RED);
    let mut batch = WidgetPaintBatch::new();
    batch.append(&red).unwrap();
    let before = batch.paints().len();
    // A rotation cannot carry a Label's half-open intrinsic frame clips: refused, contents
    // unchanged.
    let caption = WidgetPaintSnapshot::capture_label(&shown_label("l"), rect(0, 0, 20, 40))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    assert!(caption.clips().is_some(), "labels clip to their frame");
    let rotated = batch.append_transformed_clipped(
        &caption,
        VectorTransform::rotation(0.5).unwrap(),
        clip(0.0, 0.0, 40.0, 10.0),
    );
    assert!(rotated.is_err(), "{rotated:?}");
    assert_eq!(batch.paints().len(), before);
    // A translation moves the paint and its intrinsic clip, then the stationary destination
    // clip cuts it.
    batch
        .append_transformed_clipped(
            &boxed(0, BLUE),
            VectorTransform::translation(15.0, 0.0).unwrap(),
            clip(0.0, 0.0, 20.0, 10.0),
        )
        .unwrap();
    let surface = raster_batch(&batch, 40, 10);
    assert_eq!(pixel(&surface, 5, 5), RED);
    assert_eq!(pixel(&surface, 17, 5), BLUE);
    assert_eq!(
        pixel(&surface, 21, 5),
        WHITE,
        "the destination clip ends at 20"
    );
    assert_eq!(pixel(&surface, 12, 5), WHITE);

    // Capacity: the append that would pass the shared fill limit is refused at append time
    // (widget_mixed_batch.admission) and leaves the admitted contents unchanged.
    let mut full = WidgetPaintBatch::new();
    while full.paints().len() + red.fills().len() <= MAX_VECTOR_FILL_JOBS {
        full.append(&red).unwrap();
    }
    let kept = full.paints().len();
    assert!(full.append(&red).is_err());
    assert_eq!(full.paints().len(), kept);
    assert!(
        full.prepare_scene(
            dims(10, 10),
            srgb(WHITE),
            identity_scale(),
            RgbProfile::Srgb,
            coverage()
        )
        .is_ok(),
        "everything admitted still prepares"
    );

    // Single paints: an empty or off-frame clip leaves the background, and required
    // LinearSamples refuse other explicit compositing.
    for (name, empty) in [
        ("empty", clip(5.0, 5.0, 5.0, 5.0)),
        ("off frame", clip(100.0, 100.0, 120.0, 120.0)),
    ] {
        let scene = red
            .prepare_scene_clipped(
                dims(10, 10),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
                empty,
            )
            .unwrap();
        assert_eq!(count(&render(&scene), WHITE), 100, "{name}");
    }
    let selected = {
        let label = shown_label("ll");
        label.set_selectable(true).unwrap();
        label.select_region(0, 1).unwrap();
        WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40))
            .unwrap()
            .paint(dejavu(), text_style(BLACK), flat())
            .unwrap()
            .with_label_selection(
                WidgetLabelSelectionPolicy::BackgroundAndForeground {
                    background: srgb(BLUE),
                    foreground: srgb(GREEN),
                },
                flat(),
            )
            .unwrap()
    };
    assert!(selected.requires_linear_samples());
    assert!(matches!(
        selected.prepare_scene_with_compositing(
            dims(40, 40),
            srgb(WHITE),
            identity_scale(),
            RgbProfile::Srgb,
            coverage(),
            VectorCompositing::QuantizedLayers
        ),
        Err(WidgetPaintError::LinearSamplesRequired)
    ));
    let mut mixed = WidgetPaintBatch::new();
    mixed.append(&red).unwrap();
    mixed.append(&selected).unwrap();
    assert!(
        mixed.requires_linear_samples(),
        "one requiring item marks the batch"
    );

    // Lifecycle: a batch outlives its sources and prepares identically every time.
    let once = raster_batch(&batch, 40, 10).pixels().to_vec();
    drop(red);
    assert_eq!(raster_batch(&batch, 40, 10).pixels(), once.as_slice());
}

#[test]
fn label_selection_paint_refuses_out_of_order_application_and_ignores_empty_selections() {
    // Selections beyond the text clamp (GTK select_region clamps to the text length).
    let label = shown_label("ll");
    label.set_selectable(true).unwrap();
    label.select_region(0, 99).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40)).unwrap();
    let whole = snapshot
        .clone()
        .paint_label_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            0.0,
            WidgetLabelSelectionPolicy::Background(srgb(BLUE)),
        )
        .unwrap();
    assert!(count(&raster(&whole, 40, 40), BLUE) > 0);

    // An empty selection adds no background; the policy still uses up its one pass.
    label.select_region(1, 1).unwrap();
    let empty = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40)).unwrap();
    let plain = empty
        .clone()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    let none = empty
        .clone()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap()
        .with_label_selection(WidgetLabelSelectionPolicy::Background(srgb(BLUE)), flat())
        .unwrap();
    assert_eq!(none.fills().len(), plain.fills().len());
    assert!(matches!(
        none.with_label_selection(WidgetLabelSelectionPolicy::Hidden, flat()),
        Err(WidgetPaintError::LabelSelectionAlreadyPainted)
    ));

    // A reversed (cursor before anchor) selection paints the same span as the forward one.
    label.select_region(2, 0).unwrap();
    let reversed = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40))
        .unwrap()
        .paint_label_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            0.0,
            WidgetLabelSelectionPolicy::Background(srgb(BLUE)),
        )
        .unwrap();
    assert_eq!(
        raster(&reversed, 40, 40).pixels(),
        raster(&whole, 40, 40).pixels()
    );

    // Foreground recoloring requires a Label: a Button paint refuses selection entirely.
    assert!(matches!(
        boxed(0, RED).with_label_selection(WidgetLabelSelectionPolicy::Hidden, flat()),
        Err(WidgetPaintError::ExpectedLabel)
    ));
    // Shaped whole-cluster selection with a foreground recolors only the selected glyph.
    label.select_region(0, 1).unwrap();
    let shaped = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40))
        .unwrap()
        .paint_label_shaped_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            TextShapeDirection::LeftToRight,
            &latin(),
            0.0,
            WidgetLabelSelectionPolicy::BackgroundAndForeground {
                background: srgb(BLUE),
                foreground: srgb(GREEN),
            },
        )
        .unwrap();
    let surface = raster(&shaped, 40, 40);
    assert!(count(&surface, GREEN) > 0 && count(&surface, BLACK) > 0);
}

#[test]
fn entry_selection_paint_refuses_non_entries_and_placeholders_paint_no_selection() {
    let entry = Entry::new("ll").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.editable().select_region(0, Some(2));
    let snapshot = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 60, 44)).unwrap();
    let mut style = uniform_style(WHITE, RED, BLACK, 2);
    style.font_size = crate::hex_h06b_support::TEXT_SIZE;
    let policy = WidgetLabelSelectionPolicy::Background(srgb(BLUE));
    let painted = snapshot
        .clone()
        .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), policy)
        .unwrap();
    let pixels = raster(&painted, 60, 44).pixels().to_vec();
    assert!(pixels.iter().any(|p| *p == BLUE));
    assert!(matches!(
        painted.with_entry_selection(policy, flat()),
        Err(WidgetPaintError::LabelSelectionAlreadyPainted)
    ));
    assert!(matches!(
        boxed(0, RED).with_entry_selection(policy, flat()),
        Err(WidgetPaintError::ExpectedEntry)
    ));
    // A placeholder display has no selectable text.
    let hint = Entry::new("").unwrap();
    hint.widget().set_visible(true).unwrap();
    hint.set_placeholder_text(Some("hint")).unwrap();
    let placeholder = WidgetPaintSnapshot::capture_entry(&hint, rect(0, 0, 100, 44))
        .unwrap()
        .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), policy)
        .unwrap();
    assert_eq!(count(&raster(&placeholder, 100, 44), BLUE), 0);
    // Lifecycle: the selection capture survives source edits and destroy pixel for pixel.
    entry.set_text("other").unwrap();
    entry.widget().destroy();
    let again = snapshot
        .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), policy)
        .unwrap();
    assert_eq!(raster(&again, 60, 44).pixels(), pixels.as_slice());
}

#[test]
fn label_and_entry_captures_paint_identically_after_source_changes_and_destroy() {
    let label = shown_label("ab\nc");
    label.set_justify(LabelJustification::Center).unwrap();
    let mnemonic = shown_label("");
    mnemonic.set_text_with_mnemonic("_ab").unwrap();
    let wrapped = shown_label("aa bb cc");
    wrapped.set_line_wrap(true).unwrap();
    let entry = Entry::new("ab").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.set_alignment(1.0).unwrap();
    entry.set_has_frame(false);
    let style = text_style(BLACK);
    type Render = Box<dyn Fn(WidgetPaintSnapshot) -> WidgetPaint>;
    let rows: Vec<(&str, WidgetPaintSnapshot, Render)> = vec![
        (
            "justified",
            WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 120, 90)).unwrap(),
            Box::new(move |s| s.paint(dejavu(), style, flat()).unwrap()),
        ),
        (
            "shaped justified",
            WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 120, 90)).unwrap(),
            Box::new(move |s| {
                s.paint_shaped(
                    dejavu(),
                    style,
                    flat(),
                    TextShapeDirection::LeftToRight,
                    &latin(),
                )
                .unwrap()
            }),
        ),
        (
            "mnemonic",
            WidgetPaintSnapshot::capture_label(&mnemonic, rect(0, 0, 120, 48)).unwrap(),
            Box::new(move |s| {
                s.paint_with_mnemonics(
                    dejavu(),
                    style,
                    flat(),
                    WidgetMnemonicPolicy::Visible(TextUnderlineSource::Font),
                )
                .unwrap()
            }),
        ),
        (
            "shaped wrapped",
            WidgetPaintSnapshot::capture_label(&wrapped, rect(0, 0, 70, 140)).unwrap(),
            Box::new(move |s| {
                s.paint_shaped_wrapped(
                    dejavu(),
                    style,
                    flat(),
                    TextShapeDirection::LeftToRight,
                    &latin(),
                    ShapedTextWrapMode::Word,
                    0.0,
                )
                .unwrap()
            }),
        ),
        (
            "entry rtl unframed",
            WidgetPaintSnapshot::capture_entry_with_context(
                &entry,
                rect(0, 0, 120, 44),
                false,
                WidgetLayoutDirection::RightToLeft,
            )
            .unwrap(),
            Box::new(move |s| s.paint_entry(dejavu(), style, flat(), srgb(GRAY)).unwrap()),
        ),
    ];
    let before: Vec<Vec<_>> = rows
        .iter()
        .map(|(_, snapshot, render)| {
            raster(&render(snapshot.clone()), 120, 140)
                .pixels()
                .to_vec()
        })
        .collect();
    for (_, pixels) in rows.iter().zip(&before) {
        assert!(
            pixels.iter().any(|p| *p == BLACK),
            "every row paints glyphs"
        );
    }
    label.set_justify(LabelJustification::Right).unwrap();
    label.set_text("x").unwrap();
    mnemonic.set_text_with_mnemonic("a_b").unwrap();
    wrapped.set_line_wrap(false).unwrap();
    wrapped.set_ellipsize(TextEllipsizeMode::End).unwrap();
    entry.set_text("zz").unwrap();
    entry.set_has_frame(true);
    label.widget().destroy();
    mnemonic.widget().destroy();
    wrapped.widget().destroy();
    entry.widget().destroy();
    let mut failures = Vec::new();
    for ((name, snapshot, render), pixels) in rows.iter().zip(&before) {
        if raster(&render(snapshot.clone()), 120, 140).pixels() != pixels.as_slice() {
            failures.push(*name);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}
