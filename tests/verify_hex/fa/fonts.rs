//! Module: hex_toolkit.tests.verify_hex.fa.fonts
//! Purpose: Verify glyf decoding boundaries: repeated flags and deltas, implied on-curve points,
//! skipped instruction payloads, atomic malformed-glyph refusals, and composite reflection,
//! nesting, cycle, depth and argument refusals.
//! Created: 2026-12-02
//! Architecture: A DejaVu Sans copy gets a new glyf table (the original body plus crafted glyph
//! records) and a new loca whose last glyph IDs point at those records, so every case is one
//! glyph with one cause. Component targets are DejaVu's own 'l' or other crafted glyphs.

use crate::hex_h05_support::{DEJAVU_GLYPH_COUNT, GLYPH_LOWER_L, LOWER_L_INK, dejavu_bytes};
use hex_toolkit::font::{Font, FontError, GlyphId, MAX_FONT_COMPONENT_DEPTH};
use hex_toolkit::vector_path::PathCommand;

const DIRECTORY_HEADER: usize = 12;
const DIRECTORY_RECORD: usize = 16;
const HEAD_LOCA_FORMAT: usize = 50;
const LONG_LOCA: i16 = 1;
/// Simple glyph flags (OpenType glyf).
const ON: u8 = 0x01;
const REPEAT: u8 = 0x08;
const RESERVED_FLAG: u8 = 0x80;
/// Composite flags (OpenType glyf).
const WORDS: u16 = 0x0001;
const XY: u16 = 0x0002;
const SCALE: u16 = 0x0008;
const RESERVED_COMPONENT: u16 = 0x0010;
const MORE: u16 = 0x0020;
const XY_SCALE: u16 = 0x0040;
const INSTRUCTIONS: u16 = 0x0100;
const SCALED_OFFSET: u16 = 0x0800;
const UNSCALED_OFFSET: u16 = 0x1000;
/// F2DOT14 -1.0: a horizontal and vertical reflection.
const MINUS_ONE: i16 = -16384;
/// Composite chain length whose leaf decode exceeds the component depth limit.
const TOO_DEEP: usize = MAX_FONT_COMPONENT_DEPTH + 1;

fn be16(value: u16) -> [u8; 2] {
    value.to_be_bytes()
}

fn record(bytes: &[u8], tag: &[u8; 4]) -> (usize, usize, usize) {
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    (0..count)
        .map(|index| DIRECTORY_HEADER + index * DIRECTORY_RECORD)
        .find(|at| &bytes[*at..*at + 4] == tag)
        .map(|at| {
            let word = |offset: usize| {
                u32::from_be_bytes(bytes[at + offset..at + offset + 4].try_into().unwrap())
            };
            (at, word(8) as usize, word(12) as usize)
        })
        .expect("table present")
}

/// Repoint one directory record at a body appended to the file.
fn replace(bytes: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) {
    let (at, _, _) = record(bytes, tag);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let offset = bytes.len() as u32;
    bytes.extend_from_slice(body);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes[at + 8..at + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[at + 12..at + 16].copy_from_slice(&(body.len() as u32).to_be_bytes());
}

/// The first glyph ID that crafted records replace, for a given record count.
fn first_crafted(count: usize) -> u16 {
    DEJAVU_GLYPH_COUNT - count as u16
}

/// DejaVu with the last glyph IDs replaced by the given glyf records, in order.
fn crafted(glyphs: &[Vec<u8>]) -> Font {
    let mut bytes = dejavu_bytes();
    let (_, head, _) = record(&bytes, b"head");
    let format = i16::from_be_bytes([
        bytes[head + HEAD_LOCA_FORMAT],
        bytes[head + HEAD_LOCA_FORMAT + 1],
    ]);
    assert_eq!(format, LONG_LOCA, "DejaVu Sans uses long loca offsets");
    let (_, glyf_at, glyf_len) = record(&bytes, b"glyf");
    let (_, loca_at, _) = record(&bytes, b"loca");
    let mut glyf = bytes[glyf_at..glyf_at + glyf_len].to_vec();
    glyf.resize(glyf.len().next_multiple_of(4), 0);
    let total = usize::from(DEJAVU_GLYPH_COUNT);
    let mut loca: Vec<u32> = (0..=total)
        .map(|index| {
            let at = loca_at + index * 4;
            u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
        })
        .collect();
    let first = usize::from(first_crafted(glyphs.len()));
    for (index, glyph) in glyphs.iter().enumerate() {
        loca[first + index] = glyf.len() as u32;
        glyf.extend_from_slice(glyph);
        glyf.resize(glyf.len().next_multiple_of(4), 0);
    }
    loca[total] = glyf.len() as u32;
    let loca: Vec<u8> = loca
        .iter()
        .flat_map(|offset| offset.to_be_bytes())
        .collect();
    replace(&mut bytes, b"glyf", &glyf);
    replace(&mut bytes, b"loca", &loca);
    Font::from_bytes(bytes.into()).expect("only crafted glyph records changed")
}

fn header(contours: i16, bounds: [i16; 4]) -> Vec<u8> {
    let mut bytes = contours.to_be_bytes().to_vec();
    for value in bounds {
        bytes.extend(value.to_be_bytes());
    }
    bytes
}

/// One simple glyph: contour ends, instruction bytes, raw flag bytes and raw coordinate bytes.
fn simple(ends: &[u16], instructions: &[u8], flags: &[u8], coordinates: &[i16]) -> Vec<u8> {
    let mut bytes = header(ends.len() as i16, [0, 0, 100, 100]);
    for end in ends {
        bytes.extend(be16(*end));
    }
    bytes.extend(be16(instructions.len() as u16));
    bytes.extend_from_slice(instructions);
    bytes.extend_from_slice(flags);
    for value in coordinates {
        bytes.extend(value.to_be_bytes());
    }
    bytes
}

/// Word x deltas then word y deltas of the square 0,0 100,0 100,100 0,100.
const SQUARE: [i16; 8] = [0, 100, 0, -100, 0, 0, 100, 0];

/// One composite component record: flags, glyph and raw argument/transform bytes.
fn component(flags: u16, glyph: u16, tail: &[u8]) -> Vec<u8> {
    let mut bytes = be16(flags).to_vec();
    bytes.extend(be16(glyph));
    bytes.extend_from_slice(tail);
    bytes
}

fn composite(components: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = header(-1, [0, 0, 1000, 2000]);
    for part in components {
        bytes.extend_from_slice(part);
    }
    bytes
}

fn words(values: &[i16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn outline(font: &Font, glyph: u16) -> Result<Vec<String>, FontError> {
    let outline = font.glyph_outline(GlyphId::new(glyph))?;
    Ok(outline
        .path()
        .commands()
        .iter()
        .map(|command| match command {
            PathCommand::Move(point) => format!("M{},{}", point.x(), point.y()),
            PathCommand::Line(point) => format!("L{},{}", point.x(), point.y()),
            PathCommand::Quadratic { control, end } => {
                format!("Q{},{}>{},{}", control.x(), control.y(), end.x(), end.y())
            }
            PathCommand::Cubic { end, .. } => format!("C{},{}", end.x(), end.y()),
            PathCommand::Close => "Z".into(),
        })
        .collect())
}

fn bounds(font: &Font, glyph: u16) -> [f64; 4] {
    let bounds = font
        .glyph_outline(GlyphId::new(glyph))
        .unwrap()
        .control_bounds()
        .unwrap();
    [
        bounds.minimum().x(),
        bounds.minimum().y(),
        bounds.maximum().x(),
        bounds.maximum().y(),
    ]
}

#[test]
fn repeated_flags_and_implied_points_build_closed_quadratic_contours() {
    let glyphs = vec![
        simple(&[3], &[], &[ON | REPEAT, 3], &SQUARE),
        simple(&[3], &[], &[ON, 0, 0, ON], &SQUARE),
        simple(&[3], &[], &[REPEAT, 3], &SQUARE),
        simple(&[1, 3], &[], &[ON | REPEAT, 3], &SQUARE),
    ];
    let font = crafted(&glyphs);
    let id = first_crafted(glyphs.len());
    assert_eq!(
        outline(&font, id).unwrap(),
        ["M0,0", "L100,0", "L100,100", "L0,100", "Z"],
        "one repeated flag covers all four points"
    );
    assert_eq!(
        outline(&font, id + 1).unwrap(),
        ["M0,0", "Q100,0>100,50", "Q100,100>0,100", "Z"],
        "two off-curve points imply the on-curve midpoint"
    );
    assert_eq!(
        outline(&font, id + 2).unwrap(),
        [
            "M0,50",
            "Q0,0>50,0",
            "Q100,0>100,50",
            "Q100,100>50,100",
            "Q0,100>0,50",
            "Z"
        ],
        "an all-off-curve contour starts at the implied last-first midpoint"
    );
    assert_eq!(
        outline(&font, id + 3).unwrap(),
        ["M0,0", "L100,0", "Z", "M100,100", "L0,100", "Z"],
        "contour ends split one point stream into closed contours"
    );
    assert_eq!(bounds(&font, id), [0.0, 0.0, 100.0, 100.0]);
}

#[test]
fn malformed_simple_glyphs_refuse_atomically_and_leave_the_font_usable() {
    let glyphs = vec![
        simple(&[1], &[], &[ON | REPEAT, 5], &[0, 0, 0, 0]),
        simple(&[0], &[], &[ON | RESERVED_FLAG], &[0, 0]),
        simple(&[3, 2], &[], &[ON | REPEAT, 3], &SQUARE),
        simple(&[1], &[], &[ON, ON], &[30000, 30000, 0, 0]),
        simple(&[1], &[], &[ON, ON], &[0]),
        {
            let mut inverted = header(1, [100, 0, 0, 100]);
            inverted.extend_from_slice(&simple(&[0], &[], &[ON], &[0, 0])[10..]);
            inverted
        },
    ];
    let font = crafted(&glyphs);
    let id = first_crafted(glyphs.len());
    let expected = [
        FontError::Malformed("flag repeat count"),
        FontError::Malformed("reserved simple flag"),
        FontError::Malformed("contour end points"),
        FontError::Malformed("simple x coordinate range"),
        FontError::Truncated,
        FontError::Malformed("glyph header bounds"),
    ];
    for (offset, error) in expected.into_iter().enumerate() {
        assert_eq!(
            outline(&font, id + offset as u16).err(),
            Some(error),
            "crafted glyph {offset}"
        );
    }
    assert_eq!(
        font.glyph_declared_bounds(GlyphId::new(id + 5)).err(),
        Some(FontError::Malformed("glyph header bounds"))
    );
    assert_eq!(
        bounds(&font, GLYPH_LOWER_L),
        LOWER_L_INK,
        "refusals keep no partial state"
    );
}

#[test]
fn instruction_payloads_are_skipped_and_empty_programs_keep_declared_bounds() {
    let mut zero = header(0, [0, 0, 0, 0]);
    zero.extend(be16(2));
    zero.extend([0xb0, 0x01]);
    let mut truncated = header(0, [0, 0, 0, 0]);
    truncated.extend(be16(5));
    truncated.push(0xb0);
    let glyphs = vec![
        simple(&[3], &[0xb0, 0x01, 0x2c], &[ON | REPEAT, 3], &SQUARE),
        zero,
        truncated,
        composite(&[component(XY | INSTRUCTIONS, GLYPH_LOWER_L, &[0, 0])])
            .into_iter()
            .chain(be16(3))
            .chain([0xb0, 0x01, 0x2c])
            .collect(),
        header(0, [0, 0, 0, 0]),
    ];
    let font = crafted(&glyphs);
    let id = first_crafted(glyphs.len());
    assert_eq!(
        outline(&font, id).unwrap(),
        ["M0,0", "L100,0", "L100,100", "L0,100", "Z"],
        "the instruction bytes are not read as flags"
    );
    let empty = font.glyph_outline(GlyphId::new(id + 1)).unwrap();
    assert!(empty.path().commands().is_empty());
    assert!(empty.control_bounds().is_none());
    assert_eq!(
        empty.declared_bounds().map(|bounds| bounds.x_max),
        Some(0),
        "a zero-contour program keeps its declared header"
    );
    assert_eq!(outline(&font, id + 2).err(), Some(FontError::Truncated));
    assert_eq!(
        bounds(&font, id + 3),
        LOWER_L_INK,
        "composite instructions are skipped after the last component"
    );
    assert!(
        outline(&font, id + 4).unwrap().is_empty(),
        "a header-only glyph"
    );
    assert_eq!(
        font.glyph_outline(GlyphId::new(DEJAVU_GLYPH_COUNT)).err(),
        Some(FontError::InvalidGlyph)
    );
}

#[test]
fn reflected_and_nested_components_keep_order_and_offsets_without_scaling_them() {
    let count = 3;
    let id = first_crafted(count);
    let mut reflected = words(&[1000, 0]);
    reflected.extend(MINUS_ONE.to_be_bytes());
    let glyphs = vec![
        composite(&[component(XY | WORDS | SCALE, GLYPH_LOWER_L, &reflected)]),
        composite(&[
            component(XY | MORE, id, &[0, 0]),
            component(XY, GLYPH_LOWER_L, &[10, 20]),
        ]),
        composite(&[component(
            XY | WORDS | XY_SCALE | SCALED_OFFSET,
            GLYPH_LOWER_L,
            &words(&[100, 0, 8192, 16384]),
        )]),
    ];
    let font = crafted(&glyphs);
    let [left, bottom, right, top] = LOWER_L_INK;
    assert_eq!(
        bounds(&font, id),
        [1000.0 - right, -top, 1000.0 - left, -bottom],
        "F2DOT14 -1 reflects both axes before the unscaled offset"
    );
    let nested = outline(&font, id + 1).unwrap();
    let moves: Vec<&String> = nested
        .iter()
        .filter(|command| command.starts_with('M'))
        .collect();
    assert_eq!(moves.len(), 2);
    let stem = font
        .glyph_outline(GlyphId::new(GLYPH_LOWER_L))
        .unwrap()
        .path()
        .commands()[0];
    let PathCommand::Move(start) = stem else {
        panic!("outlines start with a move: {stem:?}");
    };
    assert_eq!(
        moves[1],
        &format!("M{},{}", start.x() + 10.0, start.y() + 20.0),
        "components keep source order and the second keeps its byte offset"
    );
    assert_eq!(
        bounds(&font, id + 1),
        [left + 10.0, -top, 1000.0 - left, top + 20.0]
    );
    assert_eq!(
        bounds(&font, id + 2),
        [0.5 * left + 50.0, bottom, 0.5 * right + 50.0, top],
        "a scaled offset is transformed by the component's x scale"
    );
}

#[test]
fn composite_cycles_depth_and_malformed_arguments_refuse_atomically() {
    let count = 6 + TOO_DEEP;
    let id = first_crafted(count);
    let chain = id + 6;
    let mut glyphs = vec![
        composite(&[component(XY, id, &[0, 0])]),
        composite(&[component(0, GLYPH_LOWER_L, &[0, 0])]),
        composite(&[component(XY | RESERVED_COMPONENT, GLYPH_LOWER_L, &[0, 0])]),
        composite(&[component(
            XY | SCALED_OFFSET | UNSCALED_OFFSET,
            GLYPH_LOWER_L,
            &[0, 0],
        )]),
        composite(&[component(
            XY | SCALE | XY_SCALE,
            GLYPH_LOWER_L,
            &[0, 0, 0x40, 0, 0x40, 0, 0x40, 0],
        )]),
        composite(&[
            component(XY | MORE, GLYPH_LOWER_L, &[0, 0]),
            component(0, GLYPH_LOWER_L, &[99, 0]),
        ]),
    ];
    for link in 0..TOO_DEEP {
        let target = if link + 1 == TOO_DEEP {
            GLYPH_LOWER_L
        } else {
            chain + link as u16 + 1
        };
        glyphs.push(composite(&[component(XY, target, &[0, 0])]));
    }
    let font = crafted(&glyphs);
    let expected = [
        FontError::CompositeCycle,
        FontError::Malformed("first component must use XY arguments"),
        FontError::Malformed("reserved composite flags"),
        FontError::Malformed("conflicting component offsets"),
        FontError::Malformed("multiple component transforms"),
        FontError::Unsupported("composite parent phantom/missing point"),
    ];
    for (offset, error) in expected.into_iter().enumerate() {
        assert_eq!(
            outline(&font, id + offset as u16).err(),
            Some(error),
            "crafted composite {offset}"
        );
    }
    assert_eq!(
        outline(&font, chain).err(),
        Some(FontError::Capacity("component depth")),
        "{TOO_DEEP} nested composites exceed the depth limit"
    );
    assert_eq!(
        bounds(&font, chain + 1),
        LOWER_L_INK,
        "one level shallower decodes to the leaf"
    );
    assert_eq!(bounds(&font, GLYPH_LOWER_L), LOWER_L_INK);
}
