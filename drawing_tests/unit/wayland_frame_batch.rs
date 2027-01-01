use super::*;

#[test]
fn nested_frames_defer_release_until_outer_drop() {
    let surfaces = WaylandSurfaceRegistry::default();
    let outer = surfaces.begin_frame().unwrap();
    let inner = surfaces.begin_frame().unwrap();
    drop(inner);
    assert!(surfaces.in_frame());
    drop(outer);
    assert!(!surfaces.in_frame());
}
