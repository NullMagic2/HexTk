//! Window input regressions.
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::Window;

#[test]
fn window_first_keypress_rebuilds_key_table_without_refcell_panic() {
    let window = Window::new();
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 1,
            state: 0,
            keyval: u32::from(b'a'),
            hardware_keycode: 38,
            group: 0,
            is_modifier: false,
            text: b"a".to_vec(),
        })
        .expect("set key payload");

    // First keypress hits key_table() while cache is None and invokes rebuild_key_table().
    let activated = window
        .activate_key(&event)
        .expect("first keypress must not panic on RefCell borrow");
    assert!(!activated);

    // Second keypress hits warm cache cleanly as well.
    let activated_again = window
        .activate_key(&event)
        .expect("cached keypress must succeed");
    assert!(!activated_again);
}
