use super::*;

#[test]
fn motion_compression_preserves_drag_boundaries() {
    use crate::x11::{X11InputEvent, X11InputKind};
    let sample = X11InputEvent {
        kind: X11InputKind::Motion, detail: 0, time_ms: 1, root: 1, window: 2, child: 0,
        root_x: 0, root_y: 0, x: 0, y: 0, state: 256, same_screen: true,
    };
    let event = |input| X11Event { sequence: None, synthetic: false, kind: X11EventKind::Input(input) };
    let first = event(sample);
    let matches = |next| same_pointer_motion(&first, &event(next));
    assert!(matches(X11InputEvent { x: 20, time_ms: 2, ..sample }));
    assert!(!matches(X11InputEvent { kind: X11InputKind::ButtonRelease, ..sample }));
    assert!(!matches(X11InputEvent { window: 3, ..sample }));
    assert!(!matches(X11InputEvent { state: 257, ..sample }));
}
