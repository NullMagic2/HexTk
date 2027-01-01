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
