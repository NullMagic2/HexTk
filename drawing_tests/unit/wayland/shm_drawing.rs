use super::*;

#[test]
fn reused_shm_slot_updates_only_missed_rectangles() {
    let mut words = [0u32; 12];
    let mut slot = ShmSlot {
        buffer: ptr::null_mut(),
        pool: ptr::null_mut(),
        data: words.as_mut_ptr().cast(),
        size: std::mem::size_of_val(&words),
        width: 4,
        height: 3,
        initialized: false,
        missing: Vec::new(),
        busy: Arc::new(AtomicBool::new(false)),
        busy_raw: ptr::null(),
    };
    slot.write_rgba(&[RgbaPixel::BLACK; 12], false);
    assert_eq!(words, [0xff00_0000; 12]);
    add_damage(&mut slot.missing, PixelRect::new(1, 0, 2, 2).unwrap());
    add_damage(&mut slot.missing, PixelRect::new(3, 2, 1, 1).unwrap());
    slot.write_rgba(&[RgbaPixel::WHITE; 12], false);
    assert!(slot.missing.is_empty());
    for (i, word) in words.into_iter().enumerate() {
        assert_eq!(word, if [1, 2, 5, 6, 11].contains(&i) { u32::MAX } else { 0xff00_0000 });
    }
    // Once initialized, an empty missing list must not rewrite the whole buffer.
    let snapshot = words;
    slot.write_rgba(&[RgbaPixel::new(10, 20, 30, 255); 12], false);
    assert_eq!(words, snapshot);
}
