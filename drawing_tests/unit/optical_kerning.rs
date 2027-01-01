use crate::font::Font;
use crate::text_run::{
    ShapedTextRun, ShapedTextRunOptions, TextShapeDirection, TextShapeFeature, TextShapingConfig,
};
use crate::vector_path::PathPoint;
use std::sync::Arc;

const SANS: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
const MONO: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf";
const SIZE: f64 = 64.0;
fn shape(face: &str, text: &str, explicit: bool) -> ShapedTextRun {
    let font = Arc::new(Font::from_bytes(std::fs::read(face).unwrap().into()).unwrap());
    let mut config = TextShapingConfig::new(*b"Latn");
    if explicit {
        config.features.push(TextShapeFeature {
            tag: *b"kern",
            value: 1,
            bytes: None,
        });
    }
    let options = ShapedTextRunOptions::new(
        PathPoint::new(0., 0.).unwrap(),
        SIZE,
        TextShapeDirection::LeftToRight,
    );
    ShapedTextRun::from_text(font, text, options, &config).unwrap()
}

#[test]
fn respects_positioned_pairs_cluster_boundaries_and_monospace() {
    for text in ["AV", "To", "HI", "ffi", "A\u{301}V", "L A", "A\u{301}"] {
        assert_eq!(
            shape(SANS, text, false).advance(),
            shape(SANS, text, true).advance(),
            "{text}"
        );
    }
    assert_eq!(
        shape(MONO, "LTAV", false).advance(),
        shape(MONO, "LTAV", true).advance()
    );
}

#[test]
fn tucked_pair_updates_layout_and_repositioning_together() {
    let text = "LJLYLTLVFWFWTJATVAKTLCXYWA";
    let run = shape(SANS, text, false);
    let engine = shape(SANS, text, true);
    assert_eq!(run.advance_units, engine.advance_units);
    assert!(run.advance()[0] < engine.advance()[0]);
    let advance = run.advance()[0];
    let moved = run.reposition(PathPoint::new(1.5, 0.).unwrap()).unwrap();
    let last = moved.glyphs().len() - 1;
    assert_eq!(
        moved.glyphs()[last].baseline.x() + moved.glyph_advance(last).unwrap()[0],
        advance + 1.5
    );
}
