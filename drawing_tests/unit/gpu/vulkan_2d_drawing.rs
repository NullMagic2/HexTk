use super::*;

#[test]
fn image_atlas_grows_for_pictures_larger_than_its_first_size() {
    let first = (IMAGE_ATLAS_DIM, IMAGE_ATLAS_DIM);
    let (slots, size) = pack_images(&[(48, 48), (100, 20)], first, 16384);
    assert!(slots.iter().all(Option::is_some));
    assert_eq!(size, first);

    // Two full-screen pictures of a 4K monitor.
    let (slots, size) = pack_images(&[(3840, 2160), (3840, 2160)], first, 16384);
    assert_eq!(slots[0], Some(AtlasSlot { x: 1, y: 1, w: 3840, h: 2160 }));
    assert_eq!(slots[1], Some(AtlasSlot { x: 1, y: 2162, w: 3840, h: 2160 }));
    assert_eq!(size, (3842, 4323));

    // The device limit is never exceeded, and an empty picture has no place.
    let (slots, size) = pack_images(&[(3840, 2160), (5000, 10), (0, 4), (3840, 2160)], first, 4096);
    assert!(slots[0].is_some() && slots[1..].iter().all(Option::is_none));
    assert_eq!(size, (3842, 2162));
}

#[test]
fn rounded_corners_survive_an_interior_last_pass() {
    let bounds = PixelRect::new(0, 0, 1024, 768).unwrap();
    let child = PixelRect::new(250, 200, 32, 16).unwrap();
    let cuts = crate::gdk_window::rounded_corner_cuts(1024, 768, [20.; 4]);
    let cleared = |clip| pass_corner_cuts(bounds, clip, &cuts);
    assert_eq!(cleared(bounds).map(|r| r.width() * r.height()).sum::<u32>(), 296);
    assert!(cleared(bounds).chain(cleared(child)).eq(cuts.iter().copied()));
    assert_eq!(cleared(child).count(), 0);
    let corner = PixelRect::new(0, 0, 3, 2).unwrap();
    assert_eq!(cleared(corner).map(|r| r.width() * r.height()).sum::<u32>(), 6);
}
