use super::*;

#[test]
fn swap_images_keep_damage_until_individually_updated() {
    let mut images = [SwapDamage::default(), SwapDamage::default()];
    let first = PixelRect::new(20, 15, 8, 100).unwrap();
    let second = PixelRect::new(27, 20, 10, 95).unwrap();
    images[0].initialized = true;
    for image in &mut images { image.add(first); }
    assert!(images[1].pending.is_empty());
    images[1].presented();
    for image in &mut images { image.add(second); }
    assert_eq!(images[0].pending, [PixelRect::new(20, 15, 17, 100).unwrap()]);
    assert_eq!(images[1].pending, [second]);
    let status = PixelRect::new(200, 280, 200, 20).unwrap();
    for image in &mut images { image.add(status); }
    images[0].presented();
    assert!(images[0].pending.is_empty());
    assert_eq!(images[1].pending, [second, status]);
}

#[test]
fn many_missed_passes_remain_bounded_and_covered() {
    let mut image = SwapDamage::default();
    image.presented();
    let clips: Vec<_> = (0..50).map(|i| PixelRect::new(i*40, i*10, 4, 4).unwrap()).collect();
    for &clip in &clips { image.add(clip); }
    assert!(image.pending.len() <= 8);
    for clip in clips {
        assert!(image.pending.iter().any(|r| r.intersection(clip) == Some(clip)));
    }
}

#[test]
fn scroll_tiles_preserve_overlapping_rows_in_both_directions() {
    let rect = PixelRect::new(1, 2, 9, 11).unwrap();
    let original: Vec<_> = (0..14 * 12).collect();
    for dy in [-11i32, -9, -4, -1, 1, 4, 9, 11] {
        let mut pixels = original.clone();
        let mut expected = original.clone();
        let index = |x: i64, y: i64| (y * 12 + x) as usize;
        for y in rect.y()..rect.bottom() {
            let src = y - i64::from(dy);
            if (rect.y()..rect.bottom()).contains(&src) {
                for x in rect.x()..rect.right() {
                    expected[index(x,y)] = original[index(x,src)];
                }
            }
        }
        for_scroll_tiles(rect, dy, 4, |from, to| {
            let scratch = pixels.clone();
            for y in 0..i64::from(from.height()) {
                for x in 0..i64::from(from.width()) {
                    pixels[index(to.x()+x,to.y()+y)] = scratch[index(from.x()+x,from.y()+y)];
                }
            }
        });
        assert_eq!(pixels, expected);
    }
}
