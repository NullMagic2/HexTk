//! Module: hex_toolkit.tests.verify_hex.fb.paint
//! Purpose: Verify Entry paint identity provenance, selection and mnemonic paint histories,
//! background refusals that return the paint, and WidgetPaintBatch admission and item records.
//! Created: 2026-12-02
//! Architecture: Real Label, Entry and Button paints are captured and painted with the shared
//! test palette; histories are compared with the final fill and clip inventories.

use crate::hex_h06b_support::{
    BLACK, BLUE, GRAY, GREEN, WHITE, dejavu, rect, srgb, text_style, uniform_style,
};
use hex_toolkit::css::{CssNode, CssState, CssStylesheet, resolve_css};
use hex_toolkit::entry::Entry;
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::text_layout::{TextUnderlineMarkKind, TextUnderlineSource};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::{MAX_VECTOR_FILL_JOBS, VectorClipRect, VectorRenderError};
use hex_toolkit::vector_transform::VectorTransform;
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_paint::{
    WidgetLabelSelectionPolicy, WidgetMnemonicPolicy, WidgetPaint, WidgetPaintBatch,
    WidgetPaintError, WidgetPaintSnapshot, WidgetSelectionFragmentPolicy,
};
use std::sync::Arc;

const GRADIENT: &str = "* { background-color: #00ff00; background-image: linear-gradient(to right, #ff0000, #0000ff); }";
const APPLICATION: u32 = 600;

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn both() -> WidgetLabelSelectionPolicy {
    WidgetLabelSelectionPolicy::BackgroundAndForeground {
        background: srgb(BLUE),
        foreground: srgb(GREEN),
    }
}

fn computed(name: &str) -> hex_toolkit::css::CssComputedStyle {
    let sheet = CssStylesheet::parse(GRADIENT, APPLICATION).unwrap();
    let node = CssNode::new(name, None, &[], CssState::default()).unwrap();
    resolve_css(&[&sheet], &[node]).unwrap()
}

fn selected(text: &str, start: i32, end: i32) -> Label {
    let label = Label::new(text);
    label.widget().set_visible(true).unwrap();
    label.set_xalign(0.0).unwrap();
    label.set_yalign(0.0).unwrap();
    label.set_selectable(true).unwrap();
    label.select_region(start, end).unwrap();
    label
}

fn button_paint(x: i64) -> WidgetPaint {
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    WidgetPaintSnapshot::capture_button(&button, rect(x, 0, 40, 4))
        .unwrap()
        .paint(dejavu(), uniform_style(GREEN, GREEN, GREEN, 0), flat())
        .unwrap()
}

#[test]
fn entry_and_spin_paint_policies_copy_the_editable_identity_and_display_revision() {
    let entry = Entry::new("secret").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.set_visibility(false);
    entry.editable().select_region(1, Some(3));
    let snapshot = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 60, 30)).unwrap();
    let policy = *snapshot.entry().unwrap();
    assert_eq!(policy.editable, entry.editable().identity());
    assert_eq!(policy.display_revision, entry.presentation_epoch());
    assert_eq!((policy.selection_anchor, policy.cursor), (1, 3));
    entry.editable().set_position(Some(0));
    entry.set_visibility(true);
    assert_ne!(
        entry.editable().identity(),
        policy.editable,
        "the live entry moved on"
    );
    assert_eq!(
        snapshot.entry().unwrap().editable,
        policy.editable,
        "the capture keeps its historical identity"
    );
    let painted = snapshot
        .clone()
        .paint(dejavu(), uniform_style(WHITE, GRAY, BLACK, 2), flat())
        .unwrap();
    assert_eq!(
        painted.snapshot().entry().unwrap().editable,
        policy.editable
    );
    entry.widget().destroy();
    assert_eq!(
        snapshot.entry().unwrap().display_revision,
        policy.display_revision
    );

    let spin = SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    spin.widget().set_visible(true).unwrap();
    let captured = WidgetPaintSnapshot::capture_spin_with_context(
        &spin,
        rect(0, 0, 60, 30),
        false,
        hex_toolkit::widget_layout::WidgetLayoutDirection::LeftToRight,
    )
    .unwrap();
    assert_eq!(
        captured.entry().unwrap().editable,
        spin.entry().editable().identity(),
        "the embedded spin entry identity is copied too"
    );
}

#[test]
fn selection_histories_map_every_original_text_fill_to_its_final_fragments() {
    let all = selected("ll", 0, 2);
    let snapshot = WidgetPaintSnapshot::capture_label(&all, rect(0, 0, 40, 40)).unwrap();
    let plain = snapshot
        .clone()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    assert!(plain.selection_history().is_none());
    let recolored = snapshot
        .clone()
        .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, both())
        .unwrap();
    let history = recolored.selection_history().expect("selection painted");
    assert_eq!(history.display_bytes, 0..2);
    assert!(!history.background_fills.is_empty());
    assert_eq!(history.background_fills.start, history.text_fill_start);
    let fills = recolored.fills();
    for fragment in &history.fragments {
        assert!(fragment.fill < fills.len());
        let original = &plain.fills()[fragment.original_fill];
        let siblings = history
            .fragments
            .iter()
            .filter(|other| other.original_fill == fragment.original_fill);
        for sibling in siblings {
            assert!(
                Arc::ptr_eq(&fills[sibling.fill].path, &fills[fragment.fill].path),
                "pieces of one original fill share its immutable path"
            );
        }
        let expected = match fragment.policy {
            WidgetSelectionFragmentPolicy::Selected => srgb(GREEN),
            _ => original.color,
        };
        assert_eq!(fills[fragment.fill].color, expected);
    }
    assert!(
        history
            .fragments
            .iter()
            .any(|f| f.policy == WidgetSelectionFragmentPolicy::Selected)
    );
    let final_of_first = history.final_fills(history.text_fill_start);
    assert!(!final_of_first.is_empty());
    if history.text_fill_start > 0 {
        assert_eq!(
            history.final_fills(0),
            [0],
            "fills before the text keep their index"
        );
    }

    let entry = Entry::new("ll").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.editable().select_region(0, Some(1));
    let mut style = uniform_style(WHITE, GRAY, BLACK, 2);
    style.font_size = crate::hex_h06b_support::TEXT_SIZE;
    let entry_snapshot = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 60, 44)).unwrap();
    let background_only = entry_snapshot
        .clone()
        .paint_entry_with_selection(
            dejavu(),
            style,
            flat(),
            srgb(GRAY),
            WidgetLabelSelectionPolicy::Background(srgb(BLUE)),
        )
        .unwrap();
    let history = background_only.selection_history().unwrap().clone();
    assert_eq!(history.display_bytes, 0..1, "the original display range");
    assert!(
        history
            .fragments
            .iter()
            .all(|f| f.policy == WidgetSelectionFragmentPolicy::Unchanged)
    );
    entry.widget().destroy();
    drop(entry_snapshot);
    assert_eq!(
        background_only.selection_history(),
        Some(&history),
        "the history is owned by the paint after its sources are gone"
    );
    let again = background_only.with_entry_selection(
        hex_toolkit::widget_paint::WidgetTextSelectionPolicy::Hidden,
        flat(),
    );
    assert!(matches!(
        again,
        Err(WidgetPaintError::LabelSelectionAlreadyPainted)
    ));
}

#[test]
fn mnemonic_histories_keep_marks_and_follow_their_fills_through_selection() {
    let label = selected("_ab_c", 0, 0);
    label.set_use_underline(true).unwrap();
    let visible = WidgetMnemonicPolicy::Visible(TextUnderlineSource::Font);
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 60, 40)).unwrap();
    let unselected = snapshot
        .clone()
        .paint_with_mnemonics(dejavu(), text_style(BLACK), flat(), visible)
        .unwrap();
    let marks = unselected.mnemonic_history();
    assert_eq!(
        marks
            .iter()
            .map(|m| m.mark.scalar_index)
            .collect::<Vec<_>>(),
        [0, 2],
        "Pango underlines every marked scalar; the first is the mnemonic"
    );
    let mark = &marks[0];
    assert_eq!(mark.mark.kind, TextUnderlineMarkKind::Rendered);
    assert!(!mark.original_fills.is_empty());
    assert_eq!(
        mark.final_fills,
        mark.original_fills.clone().collect::<Vec<_>>(),
        "without selection the final fills are the original ones"
    );
    label.select_region(0, 1).unwrap();
    let selected_snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 60, 40)).unwrap();
    let recolored = selected_snapshot
        .paint_with_mnemonics(dejavu(), text_style(BLACK), flat(), visible)
        .unwrap()
        .with_label_selection(both(), flat())
        .unwrap();
    let marks = recolored.mnemonic_history();
    let mark = &marks[0];
    assert_eq!(
        mark.mark.kind,
        TextUnderlineMarkKind::Rendered,
        "the pre-selection kind is kept"
    );
    assert!(mark.final_fills.len() >= mark.original_fills.len());
    let history = recolored.selection_history().unwrap();
    for fill in &mark.final_fills {
        assert!(
            history.fragments.iter().any(|f| f.fill == *fill),
            "every final underline fill is a recorded fragment"
        );
    }
    assert!(
        mark.final_fills
            .iter()
            .any(|fill| recolored.fills()[*fill].color == srgb(GREEN)),
        "the selected underline part is recolored"
    );
    label.widget().destroy();
    assert_eq!(recolored.mnemonic_history(), marks);
    let hidden = WidgetPaintSnapshot::capture_label(&Label::new("_x"), rect(0, 0, 40, 40))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    assert!(
        hidden.mnemonic_history().is_empty(),
        "hidden mnemonics record nothing"
    );
}

#[test]
fn refused_backgrounds_hand_back_the_unchanged_paint() {
    let label = Label::new("");
    label.widget().set_visible(true).unwrap();
    let paint = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 4))
        .unwrap()
        .paint(dejavu(), uniform_style(GREEN, GREEN, GREEN, 0), flat())
        .unwrap();
    let fills = paint.fills().len();
    let refusal = paint
        .try_with_background_image(Some(&computed("label")))
        .err()
        .expect("labels take no background image");
    assert!(matches!(
        refusal.error,
        WidgetPaintError::BackgroundImageUnsupported
    ));
    let returned = refusal.paint;
    assert_eq!(returned.fills().len(), fills);
    let mixed = returned
        .try_with_background_image(None)
        .expect("no image is accepted");
    assert!(mixed.image_fill.is_none());
    assert_eq!(mixed.original_fill_indices.len(), fills);
    let button = button_paint(0)
        .try_with_background_image(Some(&computed("button")))
        .unwrap();
    assert_eq!(button.image_fill, Some(1));
}

#[test]
fn batch_items_record_ranges_fill_maps_images_transforms_and_clips() {
    let mut batch = WidgetPaintBatch::new();
    let first = button_paint(0);
    batch.append(&first).unwrap();
    let clip = VectorClipRect::new(0.0, 0.0, 20.0, 4.0).unwrap();
    let transform = VectorTransform::translation(5.0, 0.0).unwrap();
    batch
        .append_transformed_clipped(&button_paint(0), transform, clip)
        .unwrap();
    let background = button_paint(40)
        .with_background_image(Some(&computed("button")))
        .unwrap();
    batch.append_background_clipped(&background, clip).unwrap();
    let items = batch.items();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].paints, 0..first.fills().len());
    assert_eq!(
        items[0].source_fills,
        (0..first.fills().len()).collect::<Vec<_>>()
    );
    assert_eq!((items[0].transform, items[0].clip), (None, None));
    assert_eq!(
        items[1].paints.start, items[0].paints.end,
        "ranges are contiguous"
    );
    assert_eq!(items[1].transform, Some(transform));
    assert_eq!(items[1].clip, Some(clip));
    let start = items[2].paints.start;
    assert_eq!(items[2].image_fill, Some(start + 1));
    assert_eq!(
        items[2].source_fills,
        background
            .original_fill_indices
            .iter()
            .map(|index| start + index)
            .collect::<Vec<_>>()
    );
    assert_eq!(items[2].paints.end, batch.paints().len());
    assert!(matches!(
        batch.fills(),
        Err(WidgetPaintError::MixedPaintInventory)
    ));
    let recorded = items.to_vec();
    drop(first);
    drop(background);
    assert_eq!(batch.items(), recorded.as_slice(), "records own their data");
}

#[test]
fn batch_appends_admit_aggregate_work_before_publishing_anything() {
    let mut batch = WidgetPaintBatch::new();
    let one = button_paint(0);
    let per = one.fills().len();
    let mut appended = 0;
    while batch.paints().len() + per <= MAX_VECTOR_FILL_JOBS {
        batch.append(&one).unwrap();
        appended += 1;
    }
    let before = (
        batch.paints().len(),
        batch.items().len(),
        batch.clips().len(),
    );
    assert_eq!(
        batch.append(&one).err().map(|e| format!("{e:?}")),
        Some(format!(
            "{:?}",
            WidgetPaintError::WorkLimit(VectorRenderError::JobLimit)
        )),
        "the append that would exceed one scene's jobs is refused at append time"
    );
    assert_eq!(
        (
            batch.paints().len(),
            batch.items().len(),
            batch.clips().len()
        ),
        before,
        "a refused append publishes nothing"
    );
    assert_eq!(batch.items().len(), appended);
    let mut fresh = WidgetPaintBatch::new();
    fresh.append(&one).unwrap();
    assert_eq!(
        fresh.items().len(),
        1,
        "a new batch starts with empty admission totals"
    );
}
