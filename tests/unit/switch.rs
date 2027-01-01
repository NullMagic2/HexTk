use super::*;

#[test]
fn switch_request_uses_two_slider_halves_without_caption_space() {
    let switch = Switch::new();
    let width = switch.measure_class(WidgetLayoutAxis::Horizontal).unwrap();
    let height = switch.measure_class(WidgetLayoutAxis::Vertical).unwrap();
    let content = CssBoxExtents::of(&switch.widget()).unwrap().content_box(GdkRectangle {
        x: 0,
        y: 0,
        width: width.natural,
        height: height.natural,
    });
    assert_eq!(content.width, 2 * SWITCH_SLIDER_DEFAULT_SIZE);
    assert_eq!(content.height, SWITCH_SLIDER_DEFAULT_SIZE);
    let bounds = PixelRect::new(0, 0, 40, 20).unwrap();
    for (active, left) in [(false, 0), (true, 20), (false, 0)] {
        switch.set_active(active).unwrap();
        let snapshot = switch.snapshot();
        assert_eq!(snapshot.state, active);
        assert_eq!(snapshot.handle_bounds(bounds).unwrap().x(), left);
    }
}
