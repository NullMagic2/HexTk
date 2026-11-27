//! Module: hex_toolkit.tests.verify_hex.h05b.fonts_more
//! Purpose: Prove crafted cmap selection (a BMP-only format-4 font), eager cmap14 validation and
//! variation lookup, source-ordered kern accumulation, and kerning refusals reaching text runs.
//! Created: 2026-11-24
//! Architecture: Each font is a DejaVu Sans copy whose cmap or kern directory record points at a
//! body appended to the file; the format-4 and format-12 subtables are DejaVu's own bytes.

use crate::hex_h05_support::{EXACT_SIZE, GLYPH_A, GLYPH_T, GLYPH_V, dejavu_bytes, point};
use hex_toolkit::font::{Font, GlyphId};
use hex_toolkit::font_kerning::{FontKerningError, LegacyKerning};
use hex_toolkit::text_run::{TextKerningPolicy, TextRun, TextRunError, TextRunOptions};
use std::sync::Arc;

const DIRECTORY_HEADER: usize = 12;
const DIRECTORY_RECORD: usize = 16;
const GLYPH_B: u16 = 37;
const SELECTOR_ONE: u32 = 0xfe00;
const SELECTOR_TWO: u32 = 0xfe01;
const KERN_HORIZONTAL: u16 = 0x0001;
const KERN_OVERRIDE: u16 = 0x0008;

fn be16(value: u16) -> [u8; 2] {
    value.to_be_bytes()
}

fn be24(value: u32) -> [u8; 3] {
    let bytes = value.to_be_bytes();
    [bytes[1], bytes[2], bytes[3]]
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn table_record(bytes: &[u8], tag: &[u8; 4]) -> usize {
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    (0..count)
        .map(|index| DIRECTORY_HEADER + index * DIRECTORY_RECORD)
        .find(|at| &bytes[*at..*at + 4] == tag)
        .expect("table present")
}

fn with_table(tag: &[u8; 4], body: &[u8]) -> Arc<[u8]> {
    let mut bytes = dejavu_bytes();
    let at = table_record(&bytes, tag);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let offset = bytes.len() as u32;
    bytes.extend_from_slice(body);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes[at + 8..at + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[at + 12..at + 16].copy_from_slice(&(body.len() as u32).to_be_bytes());
    bytes.into()
}

/// DejaVu's own cmap subtable for one (platform, encoding) record.
fn dejavu_subtable(platform: u16, encoding: u16) -> Vec<u8> {
    let bytes = dejavu_bytes();
    let cmap = word(&bytes, table_record(&bytes, b"cmap") + 8) as usize;
    let count = usize::from(u16::from_be_bytes([bytes[cmap + 2], bytes[cmap + 3]]));
    for index in 0..count {
        let record = cmap + 4 + index * 8;
        let ids = (
            u16::from_be_bytes([bytes[record], bytes[record + 1]]),
            u16::from_be_bytes([bytes[record + 2], bytes[record + 3]]),
        );
        if ids == (platform, encoding) {
            let start = cmap + word(&bytes, record + 4) as usize;
            let format = u16::from_be_bytes([bytes[start], bytes[start + 1]]);
            let length = if format == 4 {
                usize::from(u16::from_be_bytes([bytes[start + 2], bytes[start + 3]]))
            } else {
                word(&bytes, start + 4) as usize
            };
            return bytes[start..start + length].to_vec();
        }
    }
    panic!("DejaVu lacks cmap ({platform}, {encoding})");
}

fn cmap(subtables: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let mut table = vec![0, 0];
    table.extend(be16(subtables.len() as u16));
    let mut offset = 4 + 8 * subtables.len();
    for (platform, encoding, body) in subtables {
        table.extend(be16(*platform));
        table.extend(be16(*encoding));
        table.extend((offset as u32).to_be_bytes());
        offset += body.len();
    }
    for (_, _, body) in subtables {
        table.extend(body);
    }
    table
}

/// Format-14 subtable: each selector maps B by default and A to the given glyph.
fn variations(selectors: &[u32], nondefault_glyph: u16) -> Vec<u8> {
    let header = 10 + 11 * selectors.len();
    let mut records = Vec::new();
    let mut data = Vec::new();
    for selector in selectors {
        let default_at = header + data.len();
        data.extend(1u32.to_be_bytes());
        data.extend(be24(u32::from('B')));
        data.push(0);
        let mapping_at = header + data.len();
        data.extend(1u32.to_be_bytes());
        data.extend(be24(u32::from('A')));
        data.extend(be16(nondefault_glyph));
        records.extend(be24(*selector));
        records.extend((default_at as u32).to_be_bytes());
        records.extend((mapping_at as u32).to_be_bytes());
    }
    let mut table = be16(14).to_vec();
    table.extend(((header + data.len()) as u32).to_be_bytes());
    table.extend((selectors.len() as u32).to_be_bytes());
    table.extend(records);
    table.extend(data);
    table
}

fn pairs(coverage: u16, entries: &[(u16, u16, i16)]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(be16(0));
    body.extend(be16((14 + entries.len() * 6) as u16));
    body.extend(be16(coverage));
    body.extend(be16(entries.len() as u16));
    body.extend([0; 6]);
    for (left, right, value) in entries {
        body.extend(be16(*left));
        body.extend(be16(*right));
        body.extend(value.to_be_bytes());
    }
    body
}

fn kern(subtables: &[Vec<u8>]) -> Vec<u8> {
    let mut table = vec![0, 0];
    table.extend(be16(subtables.len() as u16));
    for subtable in subtables {
        table.extend(subtable);
    }
    table
}

#[test]
fn a_bmp_only_font_maps_through_format_four_and_variation_records_validate_eagerly() {
    let bytes = with_table(b"cmap", &cmap(&[(3, 1, dejavu_subtable(3, 1))]));
    let font = Font::from_bytes(bytes.clone()).unwrap();
    drop(bytes);
    assert_eq!(
        font.glyph_for_char('A').unwrap(),
        Some(GlyphId::new(GLYPH_A))
    );
    assert_eq!(
        font.glyph_for_char('\u{10300}').unwrap(),
        None,
        "format 4 is BMP only"
    );
    assert_eq!(
        font.glyph_for_char('\u{ffff}').unwrap(),
        None,
        "the sentinel maps nothing"
    );
    assert_eq!(font.glyph_for_char('\u{e000}').unwrap(), None);
    assert_eq!(
        font.glyph_for_variation('A', '\u{fe00}').unwrap(),
        None,
        "no format-14 record, no variation"
    );

    let unicode = dejavu_subtable(3, 10);
    let valid = with_table(
        b"cmap",
        &cmap(&[
            (0, 5, variations(&[SELECTOR_ONE], GLYPH_V)),
            (3, 10, unicode.clone()),
        ]),
    );
    let font = Font::from_bytes(valid).unwrap();
    let selector = char::from_u32(SELECTOR_ONE).unwrap();
    assert_eq!(
        font.glyph_for_variation('A', selector).unwrap(),
        Some(GlyphId::new(GLYPH_V))
    );
    assert_eq!(
        font.glyph_for_variation('B', selector).unwrap(),
        Some(GlyphId::new(GLYPH_B))
    );
    assert_eq!(font.glyph_for_variation('C', selector).unwrap(), None);
    let other = char::from_u32(SELECTOR_TWO).unwrap();
    assert_eq!(
        font.glyph_for_variation('A', other).unwrap(),
        None,
        "absent selector"
    );
    assert_eq!(
        font.glyph_for_char('A').unwrap(),
        Some(GlyphId::new(GLYPH_A)),
        "ordinary map kept"
    );

    for (name, table) in [
        (
            "unsorted selectors",
            cmap(&[
                (0, 5, variations(&[SELECTOR_TWO, SELECTOR_ONE], GLYPH_V)),
                (3, 10, unicode.clone()),
            ]),
        ),
        (
            "foreign glyph",
            cmap(&[
                (0, 5, variations(&[SELECTOR_ONE], u16::MAX)),
                (3, 10, unicode.clone()),
            ]),
        ),
    ] {
        assert!(
            Font::from_bytes(with_table(b"cmap", &table)).is_err(),
            "{name} rejects the font"
        );
    }
}

#[test]
fn kern_subtables_accumulate_in_source_order_and_refusals_reach_text_runs() {
    let table = kern(&[
        pairs(
            KERN_HORIZONTAL,
            &[(GLYPH_A, GLYPH_V, -100), (GLYPH_T, GLYPH_A, 5)],
        ),
        pairs(KERN_HORIZONTAL | KERN_OVERRIDE, &[(GLYPH_A, GLYPH_V, 0)]),
        pairs(
            KERN_HORIZONTAL,
            &[(GLYPH_A, GLYPH_V, 7), (GLYPH_T, GLYPH_A, 5)],
        ),
    ]);
    let bytes = with_table(b"kern", &table);
    let font = Arc::new(Font::from_bytes(bytes).unwrap());
    let kerning = LegacyKerning::from_font(&font).unwrap().unwrap();
    let glyph = GlyphId::new;
    assert_eq!(
        kerning.horizontal(glyph(GLYPH_A), glyph(GLYPH_V)).unwrap(),
        7,
        "an explicit zero override resets the sum, later subtables add again"
    );
    assert_eq!(
        kerning.horizontal(glyph(GLYPH_T), glyph(GLYPH_A)).unwrap(),
        10
    );
    drop(font);
    assert_eq!(
        kerning.horizontal(glyph(GLYPH_V), glyph(GLYPH_A)).unwrap(),
        0,
        "missing pairs"
    );

    // A malformed present table refuses the legacy kerning policy, not the plain one.
    let unsorted = kern(&[pairs(
        KERN_HORIZONTAL,
        &[(GLYPH_V, GLYPH_A, 1), (GLYPH_A, GLYPH_V, 1)],
    )]);
    let broken = Arc::new(Font::from_bytes(with_table(b"kern", &unsorted)).unwrap());
    let options = TextRunOptions::new(point(0.0, 0.0), EXACT_SIZE);
    let kerned = TextRun::from_text(
        broken.clone(),
        "AV",
        TextRunOptions {
            kerning: TextKerningPolicy::LegacyIfPresent,
            ..options
        },
    );
    assert!(matches!(
        kerned,
        Err(TextRunError::Kerning(FontKerningError::Malformed))
    ));
    let plain = TextRun::from_text(broken.clone(), "AV", options).unwrap();
    assert!(
        plain
            .glyphs()
            .iter()
            .all(|glyph| glyph.kerning_before == 0.0)
    );
    assert_eq!(
        Arc::strong_count(&broken),
        2,
        "only the successful run retains the font"
    );
}
