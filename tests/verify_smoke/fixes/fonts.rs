//! Module: hex_toolkit.tests.verify_smoke.fixes.fonts
//! Purpose: Regression tests for the fonts group: an Entry or Label carrying a whole-text
//! font-desc attribute (every description field set) measures, maps and follows its size, the
//! caps variant reaches shaping as OpenType features and the FontChooser preview shows the font.
//! Created: 2026-11-17
//! Architecture: Widgets run in the shared offscreen host with the fixture's one-face font map;
//! attribute lists are built through the public font-desc tag property as GTK's chooser does.

use crate::fixes::Request;
use crate::fixture::{OffscreenHost, fixture_font_map, on_scenario_stack};
use hex_toolkit::entry::Entry;
use hex_toolkit::font_chooser::{FontChooser, FontChooserWidget};
use hex_toolkit::text_attributes::{
    TEXT_FONT_SCALE, TextAttributeKey, TextAttributesValues, TextFontDescription,
    TextFontDescriptionValue, TextFontGravity, TextFontStretch, TextFontStyle, TextFontVariant,
    TextTagStyle, TextTagValue, resolve_text_attributes,
};
use hex_toolkit::text_run::{TextShapeFeature, TextShapingConfig};
use hex_toolkit::widget::{Label, LabelAttribute, LabelAttributes};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const SAMPLE: &str = "Font sample";
/// The fixture face's family; heavier and slanted requests resolve to its nearest face.
const FAMILY: &str = "Sans";
const BOLD_WEIGHT: i32 = 700;
const SMALL_POINTS: i32 = 10;
const LARGE_POINTS: i32 = 24;
const LATIN_SCRIPT: [u8; 4] = *b"Latn";
/// Feature value Pango gives a variant's OpenType features.
const FEATURE_ON: u32 = 1;
/// The chooser's default font and a larger selection of the same family.
const CHOOSER_FONT: &str = "Sans 10";
const SELECTED_FONT: &str = "Sans 20";
const SELECTED_POINTS: i32 = 20;

/// A Pango font description with family, style, variant, weight, stretch, size and gravity all
/// set, as pango_font_description_merge leaves a chooser selection.
fn full_description(points: i32, gravity: TextFontGravity) -> TextFontDescriptionValue {
    let description = TextFontDescription {
        family: Some(FAMILY.to_owned()),
        style: TextFontStyle::Italic,
        variant: TextFontVariant::SmallCaps,
        weight: BOLD_WEIGHT,
        stretch: TextFontStretch::Normal,
        size: points * TEXT_FONT_SCALE,
        gravity,
        ..TextFontDescription::default()
    };
    let value = TextFontDescriptionValue::from_description(description).unwrap();
    for field in [
        TextAttributeKey::Family,
        TextAttributeKey::Style,
        TextAttributeKey::Variant,
        TextAttributeKey::Weight,
        TextAttributeKey::Stretch,
        TextAttributeKey::Size,
        TextAttributeKey::FontGravity,
    ] {
        assert!(value.is_set(field), "{field:?} is set");
    }
    value
}

fn font_desc_style(value: TextFontDescriptionValue) -> TextTagStyle {
    let mut style = TextTagStyle::default();
    style
        .set_property("font-desc", TextTagValue::FontDescription(Some(value)))
        .unwrap();
    style
}

/// One whole-text font-desc attribute (pango_attr_font_desc_new over the full range).
fn font_desc_attributes(points: i32, gravity: TextFontGravity) -> LabelAttributes {
    LabelAttributes::new(&[LabelAttribute {
        start_byte: 0,
        end_byte: usize::MAX,
        style: font_desc_style(full_description(points, gravity)),
    }])
}

fn mapped_entry(host: &OffscreenHost, points: i32) -> Entry {
    let entry = Entry::new(SAMPLE).unwrap();
    entry
        .set_attributes(Some(&font_desc_attributes(points, TextFontGravity::South)))
        .unwrap();
    host.map(&OwnedWidget::new(entry.clone()));
    entry
}

fn mapped_label(host: &OffscreenHost, points: i32) -> Label {
    let label = Label::new(SAMPLE);
    label
        .set_attributes(Some(&font_desc_attributes(points, TextFontGravity::South)))
        .unwrap();
    host.map(&OwnedWidget::new(label.clone()));
    label
}

/// Feature tags shaping_configuration appends for a resolved font-desc style plus extra styles.
fn attribute_features(variant: TextFontVariant, extra: Option<TextTagStyle>) -> Vec<[u8; 4]> {
    let mut value = full_description(SMALL_POINTS, TextFontGravity::South);
    value.description.variant = variant;
    let styles: Vec<_> = std::iter::once(font_desc_style(value))
        .chain(extra)
        .map(Rc::new)
        .collect();
    let values = resolve_text_attributes(&TextAttributesValues::default(), &styles).unwrap();
    let configuration = values.shaping_configuration(&TextShapingConfig::new(LATIN_SCRIPT));
    configuration
        .features
        .iter()
        .map(|feature| {
            let whole_run = TextShapeFeature {
                tag: feature.tag,
                value: FEATURE_ON,
                bytes: None,
            };
            assert_eq!(*feature, whole_run, "an enabled whole-run feature");
            feature.tag
        })
        .collect()
}

#[test]
fn entry_with_full_font_desc_measures_and_maps() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let entry = mapped_entry(&host, SMALL_POINTS);
        let widget = entry.widget();
        let south = Request::of(&widget);
        assert!(south.is_non_zero(), "entry measures: {south:?}");
        let allocation = widget.allocation();
        assert!(
            allocation.width > 0 && allocation.height > 0,
            "{allocation:?}"
        );

        // Auto resolves to South for horizontal text, so the request is unchanged.
        entry
            .set_attributes(Some(&font_desc_attributes(
                SMALL_POINTS,
                TextFontGravity::Auto,
            )))
            .unwrap();
        assert_eq!(Request::of(&widget), south);
        // Vertical gravities lay out as South here; they must still measure, never fail.
        for gravity in [
            TextFontGravity::East,
            TextFontGravity::North,
            TextFontGravity::West,
        ] {
            entry
                .set_attributes(Some(&font_desc_attributes(SMALL_POINTS, gravity)))
                .unwrap();
            assert!(Request::of(&widget).is_non_zero(), "{gravity:?} measures");
        }
        assert!(widget.get_mapped(), "entry stays mapped");
        host.unmap_and_destroy(&OwnedWidget::new(entry));
    });
}

#[test]
fn entry_request_follows_the_font_desc_size() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let entry = mapped_entry(&host, SMALL_POINTS);
        let widget = entry.widget();
        let small = Request::of(&widget);
        entry
            .set_attributes(Some(&font_desc_attributes(
                LARGE_POINTS,
                TextFontGravity::South,
            )))
            .unwrap();
        let large = Request::of(&widget);
        assert!(
            large.height.minimum > small.height.minimum
                && large.height.natural > small.height.natural,
            "the text height follows the size field: {small:?} -> {large:?}"
        );
        entry
            .set_attributes(Some(&font_desc_attributes(
                SMALL_POINTS,
                TextFontGravity::South,
            )))
            .unwrap();
        assert_eq!(
            Request::of(&widget),
            small,
            "the request returns with the size"
        );
        host.unmap_and_destroy(&OwnedWidget::new(entry));
    });
}

#[test]
fn label_with_full_font_desc_measures_maps_and_follows_size() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let label = mapped_label(&host, SMALL_POINTS);
        let small = Request::of(label.widget());
        assert!(small.is_non_zero(), "label measures: {small:?}");
        for gravity in [TextFontGravity::Auto, TextFontGravity::East] {
            label
                .set_attributes(Some(&font_desc_attributes(SMALL_POINTS, gravity)))
                .unwrap();
            assert!(Request::of(label.widget()).is_non_zero(), "{gravity:?}");
        }
        label
            .set_attributes(Some(&font_desc_attributes(
                LARGE_POINTS,
                TextFontGravity::South,
            )))
            .unwrap();
        let large = Request::of(label.widget());
        assert!(
            large.width.minimum > small.width.minimum
                && large.height.minimum > small.height.minimum,
            "width and height follow the size field: {small:?} -> {large:?}"
        );
        assert!(label.widget().get_mapped(), "label stays mapped");
        assert!(label.take_render_error().is_none());
        host.unmap_and_destroy(&OwnedWidget::new(label));
    });
}

#[test]
fn font_desc_variant_reaches_shaping_as_opentype_features() {
    on_scenario_stack(|| {
        assert!(attribute_features(TextFontVariant::Normal, None).is_empty());
        assert_eq!(
            attribute_features(TextFontVariant::SmallCaps, None),
            [*b"smcp"]
        );
        assert_eq!(
            attribute_features(TextFontVariant::AllSmallCaps, None),
            [*b"smcp", *b"c2sc"]
        );
        assert_eq!(
            attribute_features(TextFontVariant::PetiteCaps, None),
            [*b"pcap"]
        );
        assert_eq!(
            attribute_features(TextFontVariant::AllPetiteCaps, None),
            [*b"pcap", *b"c2pc"]
        );
        assert_eq!(
            attribute_features(TextFontVariant::Unicase, None),
            [*b"unic"]
        );
        assert_eq!(
            attribute_features(TextFontVariant::TitleCaps, None),
            [*b"titl"]
        );
        // The font's variant features precede a font-features attribute, as in Pango.
        let mut extra = TextTagStyle::default();
        extra
            .set_property("font-features", TextTagValue::Text(Some("zero=1".into())))
            .unwrap();
        assert_eq!(
            attribute_features(TextFontVariant::SmallCaps, Some(extra)),
            [*b"smcp", *b"zero"]
        );
    });
}

#[test]
fn font_chooser_preview_shows_the_selected_font() {
    on_scenario_stack(|| {
        let widget = FontChooserWidget::new(fixture_font_map()).unwrap();
        let chooser: &FontChooser = &widget;
        assert_eq!(chooser.get_font().as_deref(), Some(CHOOSER_FONT));
        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(widget.clone());
        host.map(&owned);
        let preview = chooser.preview_entry();
        assert!(preview.widget().get_mapped(), "the preview entry maps");
        let before = Request::of(&preview.widget());
        assert!(before.is_non_zero(), "the preview measures: {before:?}");

        chooser.set_font(SELECTED_FONT).unwrap();
        let attributes = preview
            .get_attributes()
            .expect("preview carries attributes");
        let [attribute] = attributes.entries() else {
            panic!("one whole-text attribute: {:?}", attributes.entries());
        };
        assert_eq!(attribute.start_byte, 0);
        assert!(attribute.end_byte >= preview.editable().text().len());
        let shown = attribute.style.font_description_value();
        assert_eq!(shown.description.family.as_deref(), Some(FAMILY));
        assert_eq!(shown.description.size, SELECTED_POINTS * TEXT_FONT_SCALE);
        assert!(
            shown.is_set(TextAttributeKey::Variant),
            "font-desc sets the variant"
        );
        let after = Request::of(&preview.widget());
        assert!(
            after.height.minimum > before.height.minimum,
            "the preview grows with the selected size: {before:?} -> {after:?}"
        );
        assert!(widget.take_source_error().is_none());
        host.unmap_and_destroy(&owned);
    });
}
