use super::*;

#[test]
fn popup_shape_survives_partial_and_nested_child_updates() {
    let radii = [6.0, 5.0, 4.0, 3.0];
    let mut frame = vec![RgbaPixel::BLACK; 20 * 16];
    clip_rounded_pixels(&mut frame, 20, 0, 0, 20, 16, radii);
    for corner in [0, 19, 300, 319] { assert_eq!(frame[corner].alpha, 0); }
    assert_eq!(frame[170].alpha, 255);
    assert!(frame.iter().any(|p| p.alpha > 0 && p.alpha < 255));
    let mut child = vec![RgbaPixel::BLACK; 8 * 6];
    for _ in 0..2 { clip_rounded_pixels(&mut child, 8, 12, 10, 20, 16, radii); }
    for (row, expected) in frame.chunks_exact(20).skip(10).enumerate() {
        assert_eq!(&child[row * 8..row * 8 + 8], &expected[12..]);
    }
}
