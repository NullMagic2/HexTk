//! Module: hex_toolkit.tests.verify_hex.h05b.fonts_life
//! Purpose: Prove Font and LegacyKerning lifecycles: the font owns its bytes until the last handle
//! drops, decoded outlines, metrics and kerning are owned snapshots that outlive it, and a shared
//! font answers identically from another thread.
//! Created: 2026-11-24
//! Architecture: DejaVu Sans values were read independently (support constants and the raw glyf
//! records named below); crafted kern tables patch a copy of its bytes so each case has one cause.

use crate::hex_h05_support::{
    ADVANCE_A, DEJAVU_ASCENT, DEJAVU_GLYPH_COUNT, DEJAVU_UNDERLINE_POSITION,
    DEJAVU_UNDERLINE_THICKNESS, GLYPH_A, GLYPH_LOWER_L, GLYPH_SPACE, GLYPH_V, KERN_A_V,
    LOWER_L_INK, dejavu_bytes,
};
use hex_toolkit::font::{Font, FontError, GlyphDeclaredBounds, GlyphId};
use hex_toolkit::font_kerning::{FontKerningError, LegacyKerning};
use std::sync::Arc;

/// U+10300, mapped only by DejaVu's format-12 subtable.
const OLD_ITALIC_A: char = '\u{10300}';
const OLD_ITALIC_A_GLYPH: u16 = 5373;
/// Glyph 171 (eacute) is a composite record with declared bounds 113,-29..1151,1638.
const EACUTE_GLYPH: u16 = 171;
const EACUTE_DECLARED: GlyphDeclaredBounds = GlyphDeclaredBounds {
    x_min: 113,
    y_min: -29,
    x_max: 1151,
    y_max: 1638,
};
const DIRECTORY_HEADER: usize = 12;
const DIRECTORY_RECORD: usize = 16;
const KERN_HORIZONTAL_CLASSES: u16 = 0x0001 | 2 << 8;
const CLASS_KERN_A_V: i16 = -77;

fn be16(value: u16) -> [u8; 2] {
    value.to_be_bytes()
}

/// A DejaVu copy whose kern record points at the given body appended to the file.
fn with_kern(body: &[u8]) -> Arc<[u8]> {
    let mut bytes = dejavu_bytes();
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let at = (0..count)
        .map(|index| DIRECTORY_HEADER + index * DIRECTORY_RECORD)
        .find(|at| &bytes[*at..*at + 4] == b"kern")
        .expect("DejaVu has a kern table");
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let offset = bytes.len() as u32;
    bytes.extend_from_slice(body);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes[at + 8..at + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[at + 12..at + 16].copy_from_slice(&(body.len() as u32).to_be_bytes());
    bytes.into()
}

/// One version-0 kern table holding a format-2 class subtable: A is left class row 1, V is
/// right class column 1, and only that cell is nonzero.
fn class_kern_table() -> Vec<u8> {
    let mut subtable = Vec::new();
    subtable.extend(be16(0));
    subtable.extend(be16(34));
    subtable.extend(be16(KERN_HORIZONTAL_CLASSES));
    subtable.extend(be16(4));
    subtable.extend(be16(14));
    subtable.extend(be16(20));
    subtable.extend(be16(26));
    subtable.extend([be16(GLYPH_A), be16(1), be16(4)].concat());
    subtable.extend([be16(GLYPH_V), be16(1), be16(2)].concat());
    subtable.extend([0, 0, 0, 0, 0, 0]);
    subtable.extend(CLASS_KERN_A_V.to_be_bytes());
    let mut table = vec![0, 0];
    table.extend(be16(1));
    table.extend(subtable);
    table
}

#[test]
fn fonts_own_their_bytes_and_decoded_snapshots_outlive_the_font() {
    let bytes: Arc<[u8]> = dejavu_bytes().into();
    let font = Font::from_bytes(bytes.clone()).unwrap();
    assert_eq!(
        Arc::strong_count(&bytes),
        2,
        "the font retains the caller's bytes"
    );
    let outline = font.glyph_outline(GlyphId::new(GLYPH_LOWER_L)).unwrap();
    let composite = font.glyph_outline(GlyphId::new(EACUTE_GLYPH)).unwrap();
    let metrics = font.glyph_metrics(GlyphId::new(GLYPH_A)).unwrap();
    let underline = font
        .underline_metrics()
        .unwrap()
        .expect("DejaVu has post metrics");
    let kerning = LegacyKerning::from_font(&font)
        .unwrap()
        .expect("DejaVu has kern");
    assert_eq!(
        font.glyph_declared_bounds(GlyphId::new(EACUTE_GLYPH))
            .unwrap(),
        Some(EACUTE_DECLARED),
        "declared composite bounds come from the header alone"
    );
    assert_eq!(
        font.glyph_declared_bounds(GlyphId::new(GLYPH_SPACE))
            .unwrap(),
        None
    );
    assert_eq!(
        font.glyph_for_char('A').unwrap(),
        Some(GlyphId::new(GLYPH_A))
    );
    assert_eq!(
        font.glyph_for_char(OLD_ITALIC_A).unwrap(),
        Some(GlyphId::new(OLD_ITALIC_A_GLYPH))
    );
    assert_eq!(
        font.glyph_for_char('\u{e000}').unwrap(),
        None,
        "unmapped is explicit"
    );
    drop(font);
    assert_eq!(Arc::strong_count(&bytes), 1, "snapshots keep no font bytes");

    let bounds = outline.control_bounds().unwrap();
    assert_eq!(
        [
            bounds.minimum().x(),
            bounds.minimum().y(),
            bounds.maximum().x(),
            bounds.maximum().y()
        ],
        LOWER_L_INK,
        "the owned outline survives the font"
    );
    let eacute = composite.control_bounds().unwrap();
    assert!(eacute.minimum().x() >= f64::from(EACUTE_DECLARED.x_min));
    assert!(eacute.maximum().y() <= f64::from(EACUTE_DECLARED.y_max));
    assert_eq!(f64::from(metrics.advance_width), ADVANCE_A);
    assert_eq!(underline.thickness, DEJAVU_UNDERLINE_THICKNESS);
    assert_eq!(underline.position, DEJAVU_UNDERLINE_POSITION);
    assert_eq!(
        kerning
            .horizontal(GlyphId::new(GLYPH_A), GlyphId::new(GLYPH_V))
            .unwrap(),
        KERN_A_V as i32
    );
    assert!(matches!(
        kerning.horizontal(GlyphId::new(DEJAVU_GLYPH_COUNT), GlyphId::new(GLYPH_A)),
        Err(FontKerningError::InvalidGlyph)
    ));
}

#[test]
fn a_shared_font_answers_identically_on_another_thread_and_refuses_bad_ids_there() {
    let font = Arc::new(Font::from_bytes(dejavu_bytes().into()).unwrap());
    let local = (
        font.glyph_for_char('A').unwrap(),
        font.metrics().ascent,
        font.glyph_metrics(GlyphId::new(GLYPH_V)).unwrap(),
    );
    let shared = font.clone();
    let worker = std::thread::spawn(move || {
        let answer = (
            shared.glyph_for_char('A').unwrap(),
            shared.metrics().ascent,
            shared.glyph_metrics(GlyphId::new(GLYPH_V)).unwrap(),
        );
        let refused = shared.glyph_outline(GlyphId::new(DEJAVU_GLYPH_COUNT)).err();
        let selector = shared.glyph_for_variation('A', 'B').err();
        let absent = shared.glyph_for_variation('A', '\u{fe0f}').unwrap();
        (answer, refused, selector, absent)
    });
    let (answer, refused, selector, absent) = worker.join().expect("worker exits");
    assert_eq!(answer, local);
    assert_eq!(local.1, DEJAVU_ASCENT);
    assert_eq!(refused, Some(FontError::InvalidGlyph));
    assert!(
        matches!(selector, Some(FontError::Unsupported(_))),
        "non-selectors are refused"
    );
    assert_eq!(absent, None, "no cmap14 means no variation mapping");
    assert_eq!(
        Arc::strong_count(&font),
        1,
        "the worker released its handle"
    );
}

#[test]
fn class_kerning_reads_one_cell_defaults_to_class_zero_and_outlives_its_font() {
    let bytes = with_kern(&class_kern_table());
    let font = Font::from_bytes(bytes.clone()).unwrap();
    let kerning = LegacyKerning::from_font(&font)
        .unwrap()
        .expect("crafted kern present");
    drop(font);
    assert_eq!(Arc::strong_count(&bytes), 1);
    let glyph = GlyphId::new;
    assert_eq!(
        kerning.horizontal(glyph(GLYPH_A), glyph(GLYPH_V)).unwrap(),
        i32::from(CLASS_KERN_A_V)
    );
    assert_eq!(
        kerning.horizontal(glyph(GLYPH_V), glyph(GLYPH_A)).unwrap(),
        0,
        "class zero"
    );
    assert_eq!(
        kerning.horizontal(glyph(0), glyph(GLYPH_V)).unwrap(),
        0,
        "before the first glyph"
    );
    assert_eq!(
        kerning.horizontal(glyph(GLYPH_A), glyph(GLYPH_A)).unwrap(),
        0
    );
    assert!(matches!(
        kerning.horizontal(glyph(GLYPH_A), glyph(u16::MAX)),
        Err(FontKerningError::InvalidGlyph)
    ));

    // A class offset that is not a multiple of the row width refuses the whole table.
    let mut misaligned = class_kern_table();
    let left_value = 4 + 14 + 4;
    misaligned[left_value..left_value + 2].copy_from_slice(&be16(2));
    let font = Font::from_bytes(with_kern(&misaligned)).unwrap();
    assert!(matches!(
        LegacyKerning::from_font(&font),
        Err(FontKerningError::Malformed)
    ));
}
