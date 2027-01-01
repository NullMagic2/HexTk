use super::*;
use crate::vector_path::{PathBuilder, PathCommand, PathPoint};
fn outline(boxes: &[[f64; 4]]) -> FlattenedPath {
    let mut builder = PathBuilder::new();
    for &[x, y, r, b] in boxes {
        let p = |a, b| PathPoint::new(a, b).unwrap();
        for cmd in [
            PathCommand::Move(p(x, y)),
            PathCommand::Line(p(r, y)),
            PathCommand::Line(p(r, b)),
            PathCommand::Line(p(x, b)),
            PathCommand::Close,
        ] {
            builder.push(cmd).unwrap();
        }
    }
    let mut path = builder.snapshot().flatten(Default::default()).unwrap();
    path.glyph_origin = Some(PathPoint::new(0.0, 0.0).unwrap());
    path
}

#[test]
fn phase_uses_physical_quarters_and_hinted_rows() {
    assert_eq!(place(-0.125, false), (0, 0));
    assert_eq!(place(-0.2, false), (-1, 3));
    assert_eq!(place(0.875, false), (1, 0));
    assert_eq!(place(1.25, true), (1, 0));
}

#[test]
fn glyph_masks_use_physical_resolution_in_both_render_paths() {
    let mut p = outline(&[[0.0, 0.0, 1.0, 1.0]]);
    p.glyph_shape = u64::MAX;
    let path = Arc::new(p);
    for scale in [1.0, 1.25, 2.0, 4.0] {
        let transform = [scale, scale, 0.0, 0.0];
        let (area, mask) = glyph(&path, transform).unwrap();
        assert_eq!(area.width(), scale.ceil() as u32);
        assert_eq!(area.height(), scale.ceil() as u32);
        let batch = prewarm_glyph_masks(std::slice::from_ref(&path), transform);
        let (rect, cached) = batch[0].as_ref().unwrap();
        assert_eq!(area, *rect);
        assert!(Arc::ptr_eq(&mask, cached));
        if scale == 1.25 {
            assert_eq!(mask.coverage[0], 255);
            assert!((1..64).contains(&mask.coverage[1]));
        } else {
            assert!(mask.coverage.iter().all(|&v| v == 255));
        }
    }
}

#[test]
fn text_contrast_preserves_stem_width_and_fractional_edges() {
    let p = outline(&[[0.0, 0.0, 1.0, 1.0]]);
    let transform = [1.0, 1.0, 0.25, 0.0];
    let (_, sharp) = glyph(&p, transform).unwrap();
    let [left, right] = *sharp.coverage else { panic!("expected a two-pixel stem") };
    assert!(left > 191 && left < 255);
    assert!(right < 64 && right > 0);
    assert_eq!(u16::from(left) + u16::from(right), 255);
    for t in [0.0, 0.5, 1.0] {
        assert_eq!(edge_contrast(t), t);
    }
    let rgb = outline(&[[0.0, 0.0, 1.0, 1.0]]).with_coverage_mask(PathCoverageMask::Subpixel(
        crate::vector_path::PathSubpixelOrder::Rgb,
    ));
    assert_eq!(&*glyph(&rgb, transform).unwrap().1.coverage, &[191, 64]);
    let mono = p.with_coverage_mask(PathCoverageMask::Center);
    let (_, binary) = glyph(&mono, transform).unwrap();
    assert_eq!(&*binary.coverage, &[255]);
}

#[test]
fn detached_marks_clear_the_body_at_fractional_scales() {
    for base in [0.0, 3.36] {
        let mut p = outline(&[[0.0, -7.50, 1.35, base], [0.0, -10.32, 1.35, -8.75]]);
        p.glyph_hinted = true;
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 4.0] {
            let (rect, m) = glyph(&p, [scale, scale, 0.0, 0.25]).unwrap();
            let rows: Vec<_> = m
                .coverage
                .chunks(rect.width() as usize)
                .map(|r| r.iter().any(|v| *v > 0))
                .collect();
            assert_eq!(rows.first(), Some(&true));
            assert_eq!(rows.last(), Some(&true));
            assert!(rows.contains(&false));
            assert_eq!(rect.bottom(), (base * scale).round() as i64);
        }
    }
}

#[test]
fn counters_cancel_and_edges_keep_fractional_ink() {
    let p = outline(&[[0.0, 0.0, 3.0, 3.0], [1.0, 2.0, 2.0, 1.0]]);
    let (_, m) = glyph(&p, [1.0, 1.0, 0.0, 0.0]).unwrap();
    assert_eq!(&*m.coverage, &[255, 255, 255, 255, 0, 255, 255, 255, 255]);
    let mut row = [0.0; 2];
    edge(&mut row, 2, [0.0, 0.0], [2.0, 1.0]);
    assert_eq!(row, [0.25, 0.5]);
}
