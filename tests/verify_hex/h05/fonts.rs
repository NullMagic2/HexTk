//! Module: hex_toolkit.tests.verify_hex.h05.fonts
//! Purpose: Prove sfnt ownership, cmap lookups, raw metrics, glyph outlines, legacy kerning
//! and post underline metrics against independently read DejaVu Sans values.
//! Created: 2026-11-18
//! Architecture: Valid cases parse the installed DejaVu Sans; malformed cases patch a copy of
//! its bytes (directory records, appended replacement tables) so each refusal has one cause.
//! Expected numbers come from the support constants, not from the crate's own parser.

use crate::hex_h05_support::{
    ADVANCE_A, DEJAVU_ASCENT, DEJAVU_DESCENT, DEJAVU_GLYPH_COUNT, DEJAVU_UNDERLINE_POSITION,
    DEJAVU_UNDERLINE_THICKNESS, DEJAVU_UNITS_PER_EM, GLYPH_A, GLYPH_LOWER_A, GLYPH_LOWER_L,
    GLYPH_SPACE, GLYPH_T, GLYPH_V, KERN_A_V, KERN_T_LOWER_A, LOWER_L_INK, dejavu, dejavu_bytes,
};
use hex_toolkit::font::{Font, FontError, GlyphId, MAX_FONT_BYTES};
use hex_toolkit::font_kerning::{FontKerningError, LegacyKerning};
use hex_toolkit::vector_path::PathCommand;
use std::sync::Arc;

const DIRECTORY_HEADER: usize = 12;
const DIRECTORY_RECORD: usize = 16;
/// U+10300 OLD ITALIC LETTER A, mapped only by DejaVu's format-12 subtable (glyph 5373).
const OLD_ITALIC_A: char = '\u{10300}';
const OLD_ITALIC_A_GLYPH: u16 = 5373;
/// DejaVu's composite eacute: glyph 171 = e (72) at 0,0 plus acute (118) at 139,0.
const EACUTE_GLYPH: u16 = 171;
const EACUTE_BOUNDS: [f64; 4] = [113.0, -29.0, 1151.0, 1638.0];
const EACUTE_ADVANCE: u16 = 1260;
const KERN_COVERAGE_HORIZONTAL: u16 = 0x0001;
const KERN_COVERAGE_OVERRIDE: u16 = 0x0008;
const KERN_COVERAGE_VERTICAL_ONLY: u16 = 0x0000;
const KERN_COVERAGE_MINIMUM: u16 = 0x0003;
const KERN_FORMAT_THREE: u16 = 3 << 8;
const KERN_FORMAT_CLASSES: u16 = 2 << 8;

fn be16(value: u16) -> [u8; 2] {
    value.to_be_bytes()
}

/// Index and offset/length of one table directory record.
fn record(bytes: &[u8], tag: &[u8; 4]) -> (usize, usize, usize) {
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    for index in 0..count {
        let at = DIRECTORY_HEADER + index * DIRECTORY_RECORD;
        if &bytes[at..at + 4] == tag {
            let word = |offset: usize| {
                u32::from_be_bytes(bytes[at + offset..at + offset + 4].try_into().unwrap())
            };
            return (at, word(8) as usize, word(12) as usize);
        }
    }
    panic!("table {tag:?} missing");
}

/// A copy whose table points at a new 4-aligned body appended to the file.
fn with_table(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = dejavu_bytes();
    let (at, _, _) = record(&bytes, tag);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let offset = bytes.len() as u32;
    bytes.extend_from_slice(body);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes[at + 8..at + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[at + 12..at + 16].copy_from_slice(&(body.len() as u32).to_be_bytes());
    bytes
}

fn parse(bytes: Vec<u8>) -> Result<Font, FontError> {
    Font::from_bytes(bytes.into())
}

/// One kern format-0 subtable over sorted (left, right, value) pairs.
fn pair_subtable(coverage: u16, pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(be16(0));
    body.extend(be16((14 + pairs.len() * 6) as u16));
    body.extend(be16(coverage));
    body.extend(be16(pairs.len() as u16));
    body.extend([0; 6]);
    for (left, right, value) in pairs {
        body.extend(be16(*left));
        body.extend(be16(*right));
        body.extend(value.to_be_bytes());
    }
    body
}

fn kern_table(version: u16, subtables: &[Vec<u8>]) -> Vec<u8> {
    let mut table = Vec::new();
    table.extend(be16(version));
    table.extend(be16(subtables.len() as u16));
    for subtable in subtables {
        table.extend(subtable);
    }
    table
}

fn kerning(table: Vec<u8>) -> Result<Option<LegacyKerning>, FontKerningError> {
    let font = parse(with_table(b"kern", &table)).expect("only the kern table changed");
    LegacyKerning::from_font(&font)
}

fn glyph(value: u16) -> GlyphId {
    GlyphId::new(value)
}

#[test]
fn dejavu_parses_with_exact_head_hhea_cmap_and_hmtx_values() {
    let font = dejavu();
    assert_eq!(font.units_per_em(), DEJAVU_UNITS_PER_EM);
    assert_eq!(font.glyph_count(), DEJAVU_GLYPH_COUNT);
    let metrics = font.metrics();
    assert_eq!(
        (metrics.ascent, metrics.descent),
        (DEJAVU_ASCENT, DEJAVU_DESCENT)
    );
    assert_eq!(metrics.line_gap, 0);
    let capabilities = font.capabilities();
    assert!(capabilities.has_layout_tables, "GSUB, GPOS and kern exist");
    assert!(capabilities.has_hinting_tables, "fpgm, prep and cvt exist");

    // BMP lookups resolve through the format-12 map exactly as the format-4 one would.
    for (character, expected) in [
        ('A', GLYPH_A),
        ('V', GLYPH_V),
        ('a', GLYPH_LOWER_A),
        (' ', GLYPH_SPACE),
    ] {
        assert_eq!(
            font.glyph_for_char(character).unwrap(),
            Some(glyph(expected))
        );
    }
    assert_eq!(
        font.glyph_for_char(OLD_ITALIC_A).unwrap(),
        Some(glyph(OLD_ITALIC_A_GLYPH)),
        "a supplementary scalar maps through format 12"
    );
    assert_eq!(
        font.glyph_for_char('\u{e000}').unwrap(),
        None,
        "unmapped is None"
    );
    assert_eq!(font.glyph_for_char('\u{10ffff}').unwrap(), None);

    let a = font.glyph_metrics(glyph(GLYPH_A)).unwrap();
    assert_eq!(f64::from(a.advance_width), ADVANCE_A);
    assert_eq!(a.left_side_bearing, 16, "hmtx bearing equals the glyf xMin");
    // Trailing glyphs past numberOfHMetrics (6238) reuse the last long advance.
    let last = font.glyph_metrics(glyph(DEJAVU_GLYPH_COUNT - 1)).unwrap();
    let last_long = font.glyph_metrics(glyph(6237)).unwrap();
    assert_eq!(last.advance_width, last_long.advance_width);
    assert_eq!(
        font.glyph_metrics(glyph(DEJAVU_GLYPH_COUNT)),
        Err(FontError::InvalidGlyph)
    );
    let underline = font.underline_metrics().unwrap().expect("post exists");
    assert_eq!(
        (underline.position, underline.thickness),
        (DEJAVU_UNDERLINE_POSITION, DEJAVU_UNDERLINE_THICKNESS)
    );
    // DejaVu has no format-14 table: valid selectors find nothing, others are refused.
    assert_eq!(font.glyph_for_variation('a', '\u{fe0f}').unwrap(), None);
    assert_eq!(
        font.glyph_for_variation('a', 'b'),
        Err(FontError::Unsupported("non-variation-selector input"))
    );
    let coverage = font.coverage().unwrap();
    assert!(coverage.contains('é') && coverage.contains(OLD_ITALIC_A));
    assert!(!coverage.contains('\u{e000}'));

    // Owned bytes: the source buffer can go away while the font keeps answering.
    let shared: Arc<[u8]> = dejavu_bytes().into();
    let owned = Font::from_bytes(shared.clone()).unwrap();
    drop(shared);
    drop(font);
    assert_eq!(owned.glyph_for_char('T').unwrap(), Some(glyph(GLYPH_T)));
}

#[test]
fn simple_and_composite_outlines_decode_with_exact_control_bounds() {
    let font = dejavu();
    let stem = font.glyph_outline(glyph(GLYPH_LOWER_L)).unwrap();
    assert_eq!(stem.glyph(), glyph(GLYPH_LOWER_L));
    let commands = stem.path().commands();
    assert!(matches!(commands[0], PathCommand::Move(_)), "{commands:?}");
    assert!(
        matches!(commands.last(), Some(PathCommand::Close)),
        "closed contour"
    );
    assert_eq!(
        commands
            .iter()
            .filter(|command| matches!(command, PathCommand::Move(_)))
            .count(),
        1,
        "one contour"
    );
    let bounds = stem.control_bounds().unwrap();
    assert_eq!(
        [
            bounds.minimum().x(),
            bounds.minimum().y(),
            bounds.maximum().x(),
            bounds.maximum().y()
        ],
        LOWER_L_INK
    );
    let declared = stem.declared_bounds().unwrap();
    assert_eq!(
        [
            declared.x_min,
            declared.y_min,
            declared.x_max,
            declared.y_max
        ],
        [193, 0, 377, 1556]
    );
    assert_eq!(stem.metrics().advance_width, 569);

    // The composite places its accent component at (139, 0): its bounds are the union.
    let composite = font.glyph_outline(glyph(EACUTE_GLYPH)).unwrap();
    let bounds = composite.control_bounds().unwrap();
    assert_eq!(
        [
            bounds.minimum().x(),
            bounds.minimum().y(),
            bounds.maximum().x(),
            bounds.maximum().y()
        ],
        EACUTE_BOUNDS
    );
    let moves = composite
        .path()
        .commands()
        .iter()
        .filter(|command| matches!(command, PathCommand::Move(_)))
        .count();
    assert_eq!(moves, 3, "e has two contours and the acute one");
    assert_eq!(composite.metrics().advance_width, EACUTE_ADVANCE);
    assert!(
        composite
            .path()
            .commands()
            .iter()
            .any(|command| matches!(command, PathCommand::Quadratic { .. })),
        "TrueType curves stay quadratic"
    );

    // An empty loca range keeps its metrics without inventing ink.
    let space = font.glyph_outline(glyph(GLYPH_SPACE)).unwrap();
    assert!(space.control_bounds().is_none());
    assert!(space.declared_bounds().is_none());
    assert_eq!(
        font.glyph_declared_bounds(glyph(GLYPH_SPACE)).unwrap(),
        None
    );
    assert_eq!(space.metrics().advance_width, 651);
    assert_eq!(
        font.glyph_outline(glyph(u16::MAX)).err(),
        Some(FontError::InvalidGlyph)
    );
    // Snapshots are independent of the font.
    let owned = composite.into_path();
    drop(font);
    assert_eq!(owned.control_bounds(), Some(bounds));
}

#[test]
fn malformed_directories_and_required_tables_refuse_with_typed_errors() {
    assert_eq!(parse(Vec::new()).err(), Some(FontError::Truncated));
    let bytes = dejavu_bytes();
    assert!(
        parse(bytes[..DIRECTORY_HEADER + 8].to_vec()).is_err(),
        "truncated directory"
    );
    assert!(
        parse(bytes[..bytes.len() / 2].to_vec()).is_err(),
        "tables past the end"
    );

    // A renamed hmtx record keeps the directory sorted but drops a required table.
    let mut missing = dejavu_bytes();
    let (at, _, _) = record(&missing, b"hmtx");
    missing[at + 3] = b'z';
    assert_eq!(
        parse(missing).err(),
        Some(FontError::MissingTable(*b"hmtx"))
    );

    // Two records claiming overlapping byte ranges are refused.
    let mut overlapping = dejavu_bytes();
    let (_, head_offset, _) = record(&overlapping, b"head");
    let (hhea, _, _) = record(&overlapping, b"hhea");
    overlapping[hhea + 8..hhea + 12].copy_from_slice(&((head_offset + 4) as u32).to_be_bytes());
    assert!(parse(overlapping).is_err());

    // A bad unitsPerEm and an unknown loca format are refused before any lookup.
    let (_, head_offset, head_length) = record(&bytes, b"head");
    let mut head_body = bytes[head_offset..head_offset + head_length].to_vec();
    head_body[18..20].copy_from_slice(&be16(0));
    assert_eq!(
        parse(with_table(b"head", &head_body)).err(),
        Some(FontError::Malformed("unitsPerEm"))
    );
    let mut head_body = bytes[head_offset..head_offset + head_length].to_vec();
    head_body[50..52].copy_from_slice(&be16(2));
    assert_eq!(
        parse(with_table(b"head", &head_body)).err(),
        Some(FontError::Unsupported("loca format"))
    );
    assert!(MAX_FONT_BYTES > bytes.len());
}

#[test]
fn post_underline_metrics_decode_lazily_and_refuse_unsupported_headers() {
    let bytes = dejavu_bytes();
    let (_, post_offset, _) = record(&bytes, b"post");
    let mut header = bytes[post_offset..post_offset + 32].to_vec();
    header[0..4].copy_from_slice(&0x0005_0000u32.to_be_bytes());
    let font = parse(with_table(b"post", &header)).expect("post is validated lazily");
    assert_eq!(
        font.underline_metrics(),
        Err(FontError::Unsupported("post underline header version"))
    );
    let truncated = parse(with_table(b"post", &bytes[post_offset..post_offset + 10]))
        .expect("a short post does not stop parsing");
    assert_eq!(truncated.underline_metrics(), Err(FontError::Truncated));
    // Version 3 (no glyph names) still carries the common header.
    let mut version_three = bytes[post_offset..post_offset + 32].to_vec();
    version_three[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
    let names_free = parse(with_table(b"post", &version_three)).unwrap();
    let underline = names_free.underline_metrics().unwrap().unwrap();
    assert_eq!(underline.position, DEJAVU_UNDERLINE_POSITION);
    let mut absent = dejavu_bytes();
    let (at, _, _) = record(&absent, b"post");
    absent[at + 3] = b'a';
    let without = parse(absent).expect("post is optional");
    assert_eq!(without.underline_metrics(), Ok(None));
}

#[test]
fn legacy_kern_pairs_binary_search_exact_signed_values() {
    let font = dejavu();
    let table = LegacyKerning::from_font(&font)
        .unwrap()
        .expect("DejaVu has kern");
    let units =
        |left: u16, right: u16| f64::from(table.horizontal(glyph(left), glyph(right)).unwrap());
    assert_eq!(units(GLYPH_A, GLYPH_V), KERN_A_V);
    assert_eq!(units(GLYPH_V, GLYPH_A), KERN_A_V);
    assert_eq!(units(GLYPH_T, GLYPH_LOWER_A), KERN_T_LOWER_A);
    assert_eq!(units(GLYPH_A, GLYPH_A), 57.0, "A-A is a positive pair");
    assert_eq!(
        units(GLYPH_LOWER_L, GLYPH_LOWER_L),
        0.0,
        "a missing pair is zero"
    );
    assert!(matches!(
        table.horizontal(glyph(DEJAVU_GLYPH_COUNT), glyph(GLYPH_A)),
        Err(FontKerningError::InvalidGlyph)
    ));

    // Without a kern table the reader reports absence, not an error.
    let mut absent = dejavu_bytes();
    let (at, _, _) = record(&absent, b"kern");
    absent[at + 3] = b'o';
    let plain = parse(absent).unwrap();
    assert!(LegacyKerning::from_font(&plain).unwrap().is_none());
}

#[test]
fn crafted_kern_tables_add_or_override_in_source_order_and_refuse_bad_framing() {
    let horizontal = KERN_COVERAGE_HORIZONTAL;
    let additive = pair_subtable(
        horizontal,
        &[(GLYPH_A, GLYPH_V, -100), (GLYPH_V, GLYPH_A, 7)],
    );
    let second = pair_subtable(horizontal, &[(GLYPH_A, GLYPH_V, -20)]);
    let table = kerning(kern_table(0, &[additive.clone(), second]))
        .unwrap()
        .unwrap();
    assert_eq!(
        table.horizontal(glyph(GLYPH_A), glyph(GLYPH_V)).unwrap(),
        -120
    );
    assert_eq!(table.horizontal(glyph(GLYPH_V), glyph(GLYPH_A)).unwrap(), 7);

    let overriding = pair_subtable(
        horizontal | KERN_COVERAGE_OVERRIDE,
        &[(GLYPH_A, GLYPH_V, 0), (GLYPH_T, GLYPH_LOWER_A, 5)],
    );
    let table = kerning(kern_table(0, &[additive.clone(), overriding]))
        .unwrap()
        .unwrap();
    assert_eq!(
        table.horizontal(glyph(GLYPH_A), glyph(GLYPH_V)).unwrap(),
        0,
        "an explicit zero override replaces the earlier sum"
    );
    assert_eq!(table.horizontal(glyph(GLYPH_V), glyph(GLYPH_A)).unwrap(), 7);
    assert_eq!(
        table
            .horizontal(glyph(GLYPH_T), glyph(GLYPH_LOWER_A))
            .unwrap(),
        5
    );

    // Apple versions, vertical, minimum and unknown formats are explicitly unsupported.
    for refused in [
        kern_table(1, &[additive.clone()]),
        kern_table(0, &[pair_subtable(KERN_COVERAGE_VERTICAL_ONLY, &[])]),
        kern_table(0, &[pair_subtable(KERN_COVERAGE_MINIMUM, &[])]),
        kern_table(0, &[pair_subtable(horizontal | KERN_FORMAT_THREE, &[])]),
    ] {
        assert!(
            matches!(kerning(refused), Err(FontKerningError::Unsupported)),
            "unsupported coverage"
        );
    }
    // Unsorted or out-of-range pairs, truncation and nonzero padding are malformed.
    let unsorted = pair_subtable(horizontal, &[(GLYPH_V, GLYPH_A, 1), (GLYPH_A, GLYPH_V, 1)]);
    assert!(matches!(
        kerning(kern_table(0, &[unsorted])),
        Err(FontKerningError::Malformed)
    ));
    let foreign = pair_subtable(horizontal, &[(DEJAVU_GLYPH_COUNT, GLYPH_A, 1)]);
    assert!(matches!(
        kerning(kern_table(0, &[foreign])),
        Err(FontKerningError::Malformed)
    ));
    let mut short = kern_table(0, &[additive.clone()]);
    short.truncate(short.len() - 2);
    assert!(matches!(kerning(short), Err(FontKerningError::Truncated)));
    let mut padded = kern_table(0, &[additive]);
    padded.extend([0, 9]);
    assert!(matches!(kerning(padded), Err(FontKerningError::Malformed)));

    // Class tables: a zero row width or nonzero class-zero values are malformed.
    let mut classes = vec![0, 0];
    classes.extend(be16(26));
    classes.extend(be16(horizontal | KERN_FORMAT_CLASSES));
    classes.extend(be16(0));
    classes.extend([0; 6]);
    classes.extend([0; 12]);
    assert!(matches!(
        kerning(kern_table(0, &[classes])),
        Err(FontKerningError::Malformed)
    ));
}
