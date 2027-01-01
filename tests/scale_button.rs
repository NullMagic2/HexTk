use hex_toolkit::{
    Adjustment, Fixed, OwnedWidget, ScaleButton, ScaleButtonIcons, ToolkitError, Window,
    accelerator::{ACCEL_CONTROL, ACCEL_SHIFT},
    box_layout::BoxOrientation::{Horizontal, Vertical},
    gdk_event::{GdkEvent, GdkEventPayload, GdkEventType},
    icon_set::IconSize,
    image::Image,
    popover::PopoverPosition,
    scaling::ScaleFactor,
};
use std::{cell::Cell, rc::Rc};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn one_adjustment_drives_values_and_both_limits() -> Result {
    assert!(ScaleButton::with_range(1., 1., 1.).is_err());
    assert!(ScaleButton::with_range(0., 1., 0.).is_err());
    let b = ScaleButton::with_range(0., 100., 1.)?;
    assert_eq!(b.selected_icon().as_deref(), Some("scale-symbolic"));
    let notifications = Rc::new(Cell::new(0));
    let count = notifications.clone();
    b.connect_property_changed(move |prop| {
        if *prop == "value" {
            count.set(count.get() + 1)
        }
    });
    assert!(!b.get_minus_button().widget().is_sensitive());
    b.set_value(30.)?;
    b.set_value(30.)?;
    b.get_plus_button().clicked()?;
    assert_eq!(b.get_value(), 40.);
    b.get_minus_button().clicked()?;
    assert_eq!(b.get_value(), 30.);
    assert_eq!(notifications.get(), 3);
    let adj = Adjustment::new(60., 10., 90., 2., 14., 20.)?;
    b.set_adjustment(Some(adj.clone()))?;
    assert!(adj.same_owner(&b.get_scale().range().adjustment()));
    b.get_plus_button().clicked()?;
    assert_eq!(adj.get_value(), 70.);
    assert!(!b.get_plus_button().widget().is_sensitive());
    adj.set_value(10.)?;
    assert!(!b.get_minus_button().widget().is_sensitive());
    assert!(b.take_error().is_none());
    Ok(())
}

#[test]
fn provider_runs_only_when_the_requested_icon_changes() -> Result {
    #[derive(Default)]
    struct Icons(Cell<usize>);
    impl ScaleButtonIcons for Icons {
        fn resolve(&self, _: &str, _: i32) -> std::result::Result<Option<Image>, ToolkitError> {
            self.0.set(self.0.get() + 1);
            Ok(None)
        }
    }
    let icons = Rc::new(Icons::default());
    let b = ScaleButton::new(
        IconSize::BUTTON.0,
        0.,
        100.,
        1.,
        &["low".into(), "high".into()],
        Some(icons.clone()),
    )?;
    assert!(b.button().image().is_some());
    for v in 0..=100 {
        b.set_value(v as f64)?;
    }
    assert_eq!(icons.0.get(), 2);
    b.set_icon_size(IconSize::DIALOG.0)?;
    assert_eq!(icons.0.get(), 3);
    Ok(())
}

#[test]
fn orientation_and_popup_side_are_independent() -> Result {
    let b = ScaleButton::with_range(0., 100., 1.)?;
    assert_eq!(b.get_orientation(), Vertical);
    assert_eq!(b.get_popup_position(), PopoverPosition::Top);
    let win = Window::new();
    let host = Fixed::new();
    host.put(&OwnedWidget::new(b.clone()), 330, 300)?;
    win.set_child(Some(&OwnedWidget::new(host)))?;
    win.widget().show_all()?;
    let paint = || win.render_offscreen_surface(720, 660, ScaleFactor::default());
    paint()?;
    for (side, axis) in [
        (PopoverPosition::Left, Vertical),
        (PopoverPosition::Bottom, Horizontal),
        (PopoverPosition::Right, Vertical),
        (PopoverPosition::Top, Horizontal),
    ] {
        b.set_popup_position(side)?;
        b.set_orientation(axis)?;
        b.button().clicked()?;
        paint()?;
        assert!(b.take_error().is_none());
        assert_eq!(b.get_popup_position(), side);
        assert_eq!(b.get_popup().allocation().unwrap().effective_position, side);
        let plus = b.get_plus_button().widget().allocation();
        let minus = b.get_minus_button().widget().allocation();
        let track = b.get_scale().widget().allocation();
        if axis == Vertical {
            assert!(plus.y < track.y && track.y < minus.y && track.height > track.width);
        } else {
            assert!(minus.x < track.x && track.x < plus.x && track.width > track.height);
        }
        b.popdown()?;
        assert!(!b.get_popup().widget().is_visible());
    }
    let key = |name: &str, state| {
        let mut ev = GdkEvent::new(GdkEventType::KeyPress);
        ev.set_payload(GdkEventPayload::Key {
            keyval: hex_toolkit::keysym::keyval_from_name(name),
            hardware_keycode: 0,
            group: 0,
            state,
            time: 100,
            text: vec![],
            is_modifier: false,
        })
        .unwrap();
        b.widget().emit_event(&ev, true);
    };
    key("plus", ACCEL_SHIFT);
    key("Up", 0);
    key("Left", ACCEL_CONTROL);
    assert_eq!(b.get_value(), 2.);
    key("End", 0);
    assert_eq!(b.get_value(), 100.);
    key("Home", 0);
    assert_eq!(b.get_value(), 0.);
    win.widget().destroy();
    Ok(())
}

#[test]
fn volume_levels_and_mute_follow_the_shared_scale() -> Result {
    use hex_toolkit::{
        VolumeButton,
        gdk_event::{GdkEventPoint, GdkPointerEvent},
    };
    let v = VolumeButton::new(None)?;
    assert_eq!(v.get_orientation(), Vertical);
    assert!(v.is_muted());
    v.set_muted(false)?;
    assert_eq!(v.get_value(), 0.5);
    let label = v.percentage_label();
    for (level, icon, caption) in [
        (0., "muted", "0%"),
        (0.15, "low", "15%"),
        (0.52, "medium", "52%"),
        (0.68, "high", "68%"),
        (1., "high", "100%"),
    ] {
        v.get_adjustment().set_value(level)?;
        assert_eq!(v.selected_icon().unwrap(), format!("audio-volume-{icon}-symbolic"));
        assert_eq!(label.text(), caption);
    }
    v.set_value(0.68)?;
    let window = Window::new();
    window.set_child(Some(&OwnedWidget::new(v.clone())))?;
    window.widget().show_all()?;
    window.render_offscreen_surface(120, 60, ScaleFactor::default())?;
    for muted in [true, false] {
        let mut event = GdkEvent::new(GdkEventType::ButtonPress);
        let point = GdkEventPoint { x: 10., y: 10. };
        event.set_payload(GdkEventPayload::Button {
            pointer: GdkPointerEvent {
                time: 50,
                position: point,
                root: point,
                state: 0,
                axes: None,
                device: None,
            },
            button: 2,
        })?;
        assert!(v.widget().emit_event(&event, true));
        assert_eq!(v.is_muted(), muted);
        assert_eq!(label.text(), if muted { "0%" } else { "68%" });
        assert!(!v.get_popup().widget().is_visible());
    }
    assert_eq!(v.get_value(), 0.68);
    v.set_orientation(Horizontal)?;
    assert_eq!(v.get_scale().range().get_orientation(), Horizontal);
    assert!(!v.get_scale().range().get_inverted());
    v.set_orientation(Vertical)?;
    assert!(v.get_scale().range().get_inverted());
    v.set_use_symbolic(false)?;
    assert_eq!(v.selected_icon().as_deref(), Some("audio-volume-high"));
    assert!(v.take_error().is_none());
    window.widget().destroy();
    Ok(())
}
