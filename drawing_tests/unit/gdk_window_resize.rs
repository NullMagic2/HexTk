use super::*;

#[test]
fn burst_preserves_pending_damage_and_paints_exposed_pixels_once() {
    let bounds = |w, h| PixelRect::new(0, 0, w, h).unwrap();
    let pending = GdkWindowRegion::new([PixelRect::new(1, 1, 2, 2).unwrap()]);
    let grown = pending.resized_damage(bounds(8, 6), bounds(11, 9));
    let shrunk = grown.resized_damage(bounds(11, 9), bounds(10, 4));
    let final_size = shrunk.resized_damage(bounds(10, 4), bounds(12, 8));
    for y in 0..10 {
        for x in 0..14 {
            let pixel = PixelRect::new(x, y, 1, 1).unwrap();
            let hits = final_size.rectangles().iter().filter(|r| r.intersection(pixel).is_some()).count();
            let expected = x < 12 && y < 8
                && (x >= 8 || y >= 4 || ((1..3).contains(&x) && (1..3).contains(&y)));
            assert_eq!(hits, usize::from(expected), "pixel ({x}, {y})");
        }
    }
    assert!(GdkWindowRegion::default().resized_damage(bounds(8, 6), bounds(4, 4)).is_empty());
}
