use super::*;

#[test]
fn widget_state_setters_clamp_edges_and_noop_when_destroyed() {
    let widget = WidgetState::new();
    widget.set_opacity(f64::NAN);
    assert_eq!(widget.get_opacity(), 0.0);
    widget.set_opacity(f64::INFINITY);
    assert_eq!(widget.get_opacity(), 1.0);
    widget.set_opacity(f64::NEG_INFINITY);
    assert_eq!(widget.get_opacity(), 0.0);
    widget.set_opacity(1.5);
    assert_eq!(widget.get_opacity(), 1.0);
    widget.set_opacity(-0.25);
    assert_eq!(widget.get_opacity(), 0.0);
    widget.set_opacity(0.5);
    assert!((widget.get_opacity() - 0.5).abs() < 0.01);

    widget.set_margin_start(-10);
    widget.set_margin_end(-5);
    widget.set_margin_top(-1);
    widget.set_margin_bottom(-20);
    assert_eq!(widget.layout_properties().margins(), WidgetMargins::default());
    widget.set_margins(WidgetMargins { left: -3, right: 8, top: -2, bottom: 4 });
    assert_eq!(
        widget.layout_properties().margins(),
        WidgetMargins { left: 0, right: 8, top: 0, bottom: 4 }
    );

    widget.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Baseline);
    assert_eq!(widget.layout_properties().horizontal, WidgetAlignment::Fill);

    widget.set_size_request(-50, 0);
    assert_eq!(widget.size_request().as_signed(), (-1, 1));

    widget.destroy();
    widget.set_opacity(0.0);
    assert!((widget.get_opacity() - 0.5).abs() < 0.01);
    widget.set_margin_top(99);
    assert_eq!(widget.layout_properties().margins().top, 0);
}

#[test]
fn label_button_misc_alignment_and_frame_setters_clamp_edges() {
    let label = Label::new("hello");
    label.set_angle(f64::NAN);
    assert_eq!(label.angle(), 0.0);
    label.set_angle(f64::INFINITY);
    assert_eq!(label.angle(), 0.0);
    label.set_angle(f64::NEG_INFINITY);
    assert_eq!(label.angle(), 0.0);
    label.set_angle(-90.0);
    assert_eq!(label.angle(), 270.0);
    label.set_angle(450.0);
    assert_eq!(label.angle(), 90.0);
    label.set_angle(360.0);
    assert_eq!(label.angle(), 0.0);

    label.set_xalign(f32::NAN);
    label.set_yalign(f32::INFINITY);
    assert_eq!((label.xalign(), label.yalign()), (0.0, 1.0));
    label.set_xalign(f32::NEG_INFINITY);
    label.set_yalign(2.5);
    assert_eq!((label.xalign(), label.yalign()), (0.0, 1.0));
    label.set_lines(-99);
    label.set_width_chars(-10);
    label.set_max_width_chars(-20);
    assert_eq!(label.snapshot().lines, -1);
    assert_eq!(label.snapshot().width_chars, -1);
    assert_eq!(label.snapshot().max_width_chars, -1);

    let button = Button::new("ok");
    button.set_alignment(f32::NAN, f32::INFINITY);
    assert_eq!(button.alignment(), (0.0, 1.0));
    button.set_xalign(-1.0);
    button.set_yalign(2.0);
    assert_eq!(button.alignment(), (0.0, 1.0));
    button.set_image_spacing(u32::MAX);
    assert_eq!(button.image_spacing(), i16::MAX as u32);

    let misc = crate::misc::Misc::new();
    misc.set_alignment(f32::NAN, 2.0);
    assert_eq!(misc.get_alignment(), (0.0, 1.0));
    misc.set_alignment(f32::NEG_INFINITY, f32::INFINITY);
    assert_eq!(misc.get_alignment(), (0.0, 1.0));

    let alignment = crate::alignment::Alignment::new(0.5, 0.5, 1.0, 1.0).unwrap();
    alignment.set(f32::NAN, -1.0, f32::INFINITY, 2.0);
    assert_eq!(
        alignment.get_property("xalign").unwrap(),
        crate::alignment::AlignmentValue::Fraction(0.0)
    );
    assert_eq!(
        alignment.get_property("xscale").unwrap(),
        crate::alignment::AlignmentValue::Fraction(1.0)
    );

    let frame = crate::frame::Frame::default();
    frame.set_label_alignment(f32::NAN, f32::INFINITY);
    assert_eq!((frame.label_alignment().x(), frame.label_alignment().y()), (0.0, 1.0));
    let aspect = crate::frame::AspectFrame::default();
    aspect.set(f32::NEG_INFINITY, 2.0, f32::NAN, false);
    assert_eq!((aspect.policy().x(), aspect.policy().y()), (0.0, 1.0));
    assert!(aspect.policy().ratio().is_finite());
}

#[test]
fn controls_containers_text_and_window_setters_clamp_edges() {
    let entry = crate::entry::Entry::new("").unwrap();
    entry.set_alignment(f32::NAN);
    assert_eq!(entry.alignment(), 0.0);
    entry.set_alignment(f32::INFINITY);
    assert_eq!(entry.alignment(), 1.0);
    entry.set_progress_fraction(f64::NAN);
    entry.set_progress_pulse_step(f64::INFINITY);
    assert_eq!(entry.get_progress_fraction(), 0.0);
    assert_eq!(entry.get_progress_pulse_step(), 1.0);
    entry.set_progress_fraction(1.5);
    entry.set_progress_pulse_step(-0.5);
    assert_eq!(entry.get_progress_fraction(), 1.0);
    assert_eq!(entry.get_progress_pulse_step(), 0.0);

    let bar = crate::progress_bar::ProgressBar::new();
    bar.set_fraction(f64::NAN);
    bar.set_pulse_step(f64::NEG_INFINITY);
    assert_eq!(bar.fraction(), 0.0);
    assert_eq!(bar.pulse_step(), 0.0);
    bar.set_fraction(f64::INFINITY);
    bar.set_pulse_step(2.0);
    assert_eq!(bar.fraction(), 1.0);
    assert_eq!(bar.pulse_step(), 1.0);

    let hbox = crate::widget_box::WidgetBox::new(BoxOrientation::Horizontal, 0);
    hbox.set_spacing(-12);
    assert_eq!(hbox.spacing(), 0);
    hbox.set_spacing_raw(i32::MAX);
    assert_eq!(hbox.spacing(), i16::MAX);

    let grid = crate::grid::Grid::new();
    grid.set_row_spacing(u32::MAX);
    grid.set_column_spacing(u32::MAX);
    assert_eq!(grid.row_spacing(), crate::grid::MAX_GRID_SPACING);
    assert_eq!(grid.column_spacing(), crate::grid::MAX_GRID_SPACING);

    let flow = crate::flow_box::FlowBox::new();
    flow.set_max_children_per_line(0);
    assert_eq!(flow.max_children_per_line(), 1);

    let scale = crate::scale::Scale::with_range(
        BoxOrientation::Horizontal,
        0.0,
        100.0,
        1.0,
    )
    .unwrap();
    scale.set_digits(-50);
    assert_eq!(scale.digits(), -1);
    scale.set_digits(999);
    assert_eq!(scale.digits(), 64);

    let spin = crate::spin_button::SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    spin.set_digits(999);
    assert_eq!(spin.digits(), crate::spin_button::MAX_SPIN_BUTTON_DIGITS);

    let window = crate::window::Window::new();
    window.set_default_size(-50, 0);
    assert_eq!(window.default_size().width, -1);
    assert_eq!(window.default_size().height, 1);

    let scrolled = crate::scrolled_window::ScrolledWindow::new().unwrap();
    scrolled.set_min_content_width(-99);
    assert_eq!(scrolled.min_content_width(), -1);
    scrolled.set_max_content_width(200);
    scrolled.set_min_content_width(500);
    assert_eq!(scrolled.min_content_width(), 200);

    let view = crate::text_view::TextView::new().unwrap();
    view.set_top_margin(-10);
    view.set_bottom_margin(-5);
    view.set_left_margin(-2);
    view.set_right_margin(-1);
    view.set_pixels_above_lines(-8);
    view.set_pixels_below_lines(-4);
    view.set_pixels_inside_wrap(-3);
    view.set_zoom(5);
    assert_eq!(view.get_top_margin(), 0);
    assert_eq!(view.get_bottom_margin(), 0);
    assert_eq!(view.get_left_margin(), 0);
    assert_eq!(view.get_right_margin(), 0);
    assert_eq!(view.get_pixels_above_lines(), 0);
    assert_eq!(view.get_pixels_below_lines(), 0);
    assert_eq!(view.get_pixels_inside_wrap(), 0);
    assert_eq!(view.get_zoom(), 25);
    view.set_zoom(999);
    assert_eq!(view.get_zoom(), 400);
}
