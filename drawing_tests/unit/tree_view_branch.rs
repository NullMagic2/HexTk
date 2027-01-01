use super::*;

#[test]
fn default_tree_has_connected_branches_and_distinct_nested_arrow_targets() {
    let tree = TreeView::new().unwrap();
    assert!(tree.get_show_expanders());
    assert!(tree.get_enable_tree_lines());
    let root = tree.expander_slot(1, 200).unwrap();
    let child = tree.expander_slot(2, 200).unwrap();
    assert!(!root.is_empty());
    assert_eq!(root.end, child.start);
    assert_eq!(tree.expander_slot(3, 200).unwrap().start, child.end);
    tree.set_enable_tree_lines(false).unwrap();
    assert!(tree.get_show_expanders());
}

#[test]
fn curved_guide_axis_snapping_and_theme_colors_are_deterministic() {
    assert_eq!(snap_guide_axis(37.0, 1.0, 1.0), 37.5);
    assert!((snap_guide_axis(37.0, 2.0, 1.5) * 1.5 - 56.0).abs() < 1.0e-9);
    assert_eq!(snap_guide_axis(37.0, 2.0, 2.0), 37.0);

    let to_u8_rgb = |c: crate::color::ProfiledColor| {
        let [r, g, b] = c.channels();
        (
            (r * 255.0).round() as u8,
            (g * 255.0).round() as u8,
            (b * 255.0).round() as u8,
        )
    };
    let pal_for = |t: &crate::theme::Theme| crate::widget_paint::WidgetPaintPalette {
        background: t.palette.surfaces.canvas.profiled_in(crate::color::RgbProfile::Srgb),
        border: t.palette.borders.strong.profiled_in(crate::color::RgbProfile::Srgb),
        text: t.palette.text.primary.profiled_in(crate::color::RgbProfile::Srgb),
    };

    let light = crate::theme::Theme::light();
    crate::theme::set_theme(light.clone());
    let light_guide = to_u8_rgb(tree_guide_color(false, true, pal_for(&light)).unwrap());
    assert_eq!(light_guide, (0x92, 0xa4, 0xbc));

    let dark = crate::theme::Theme::dark();
    crate::theme::set_theme(dark.clone());
    let dark_guide = to_u8_rgb(tree_guide_color(false, true, pal_for(&dark)).unwrap());
    let dark_bg = to_u8_rgb(dark.palette.surfaces.canvas.profiled_in(crate::color::RgbProfile::Srgb));
    let lift = (i32::from(dark_guide.0) - i32::from(dark_bg.0))
        + (i32::from(dark_guide.1) - i32::from(dark_bg.1))
        + (i32::from(dark_guide.2) - i32::from(dark_bg.2));
    assert!(lift >= 45, "dark guide should be subtly brighter than canvas, got lift {lift}");
    crate::theme::set_theme(light);
}
