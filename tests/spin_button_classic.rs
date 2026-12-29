use hex_toolkit::{
    FontChooserWidget, OwnedWidget, SpinButton, Window,
    accelerator::{ACCEL_CONTROL, ACCEL_SHIFT},
    gdk_event::{GdkEvent, GdkEventPayload, GdkEventType},
    system_fonts::default_font_map,
    text_attributes::TEXT_FONT_SCALE,
    theme::{StyleEngine, Theme},
};

fn key(b: &SpinButton, name: &str, state: u32) {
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
}

#[test]
fn bookends_and_shortcuts_share_the_adjustment() -> Result<(), Box<dyn std::error::Error>> {
    let win = Window::new();
    let b = SpinButton::with_range(8., 20., 2.)?;
    b.set_value(16.)?;
    let engine = StyleEngine::new(Theme::light());
    win.set_child(Some(&OwnedWidget::new(b.clone())))?;
    engine.bind_context(&b.widget().get_style_context()?);
    win.widget().show_all()?;
    win.render_offscreen_surface(201, 44, hex_toolkit::scaling::ScaleFactor::new(1, 1)?)?;
    let area = b.entry().get_text_area_size()?;
    assert_eq!(area.x * 2 + area.width, b.widget().allocation().width);
    assert!(area.x >= 30 && area.width >= 40);
    assert_eq!(b.entry().alignment(), 0.5);
    for (name, state, value) in [
        ("plus", 0, 18),
        ("plus", ACCEL_SHIFT, 20),
        ("KP_Add", 0, 20),
        ("minus", 0, 18),
        ("KP_Subtract", 0, 16),
        ("plus", ACCEL_CONTROL, 16),
        ("minus", ACCEL_CONTROL, 16),
    ] {
        key(&b, name, state);
        assert_eq!(b.value(), f64::from(value), "{name}");
        assert_eq!(b.entry().get_text()?, value.to_string());
    }
    b.set_wrap(true)?;
    b.set_value(8.)?;
    key(&b, "minus", 0);
    assert_eq!(b.value(), 20.);
    key(&b, "plus", 0);
    assert_eq!(b.value(), 8.);
    win.widget().destroy();
    Ok(())
}

#[test]
fn font_size_tracks_both_shortcuts() -> Result<(), Box<dyn std::error::Error>> {
    let c = FontChooserWidget::new(default_font_map())?;
    c.size_input().set_value(16.)?;
    key(&c.size_input(), "plus", ACCEL_SHIFT);
    assert_eq!(c.font_size(), 17 * TEXT_FONT_SCALE);
    key(&c.size_input(), "minus", 0);
    assert_eq!(c.font_size(), 16 * TEXT_FONT_SCALE);
    Ok(())
}

#[test]
#[ignore = "uses xdotool on an isolated X11 display"]
fn native_spin_input() -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::{
        Entry, WidgetBox, application::ApplicationRuntime, box_layout::BoxOrientation,
        toolkit_init::GtkInitialization,
    };
    use std::time::{Duration, Instant};
    let manager = hex_toolkit::GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    let mut args = vec!["spin-test".into()];
    assert!(
        runtime
            .context()
            .wait_future(init.init_check(&mut args), timeout)?
    );
    let win = Window::with_environment(&runtime.window_environment())?;
    win.set_accept_focus(false);
    win.set_default_size(224, 100);
    let b = SpinButton::with_range(1., 100., 1.)?;
    b.set_value(16.)?;
    let other = Entry::new("")?;
    let host = WidgetBox::new(BoxOrientation::Vertical, 4);
    host.add(OwnedWidget::new(b.clone()))?;
    host.add(OwnedWidget::new(other.clone()))?;
    win.set_child(Some(&OwnedWidget::new(host)))?;
    let engine = StyleEngine::new(Theme::light());
    engine.bind_context(&b.widget().get_style_context()?);
    win.widget().show_all()?;
    let wait = |what: &str, condition: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < timeout,
                "{what}: value {}, text {:?}, focus {}, rect {:?}",
                b.value(),
                b.entry().get_text(),
                b.widget().has_focus(),
                b.widget().allocation()
            );
            runtime.main_loop().main_iteration_do(false).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    wait("mapping", &|| b.widget().get_mapped());
    let id = win
        .widget()
        .get_window()
        .unwrap()
        .native_window()
        .id()
        .to_string();
    let run = |args: &[&str]| {
        assert!(
            std::process::Command::new("xdotool")
                .args(args)
                .status()
                .unwrap()
                .success()
        )
    };
    run(&["windowfocus", &id]);
    let click = |x: i32, y: i32| {
        run(&[
            "mousemove",
            "--window",
            &id,
            &x.to_string(),
            &y.to_string(),
            "click",
            "1",
        ])
    };
    let a = b.widget().allocation();
    let y = a.y + a.height / 2;
    click(a.x + a.width / 2, y);
    wait("entry focus", &|| b.widget().has_focus());
    let step = |name: &str, value: i32| {
        run(&["key", name]);
        wait(name, &|| {
            b.value() == f64::from(value) && b.entry().get_text().unwrap() == value.to_string()
        });
    };
    step("shift+equal", 17);
    step("minus", 16);
    click(a.x + 22, y);
    wait("left", &|| b.value() == 15.);
    // Xvfb evdev keypad keycodes. xdotool synthesizes Alt when given the
    // symbolic KP_Add name on maps with multiple levels for this key.
    step("86", 16);
    click(a.x + a.width - 22, y);
    wait("right", &|| b.value() == 17.);
    step("82", 16);
    let r = other.widget().allocation();
    click(r.x + 15, r.y + r.height / 2);
    wait("sibling focus", &|| other.widget().has_focus());
    run(&["key", "minus", "shift+equal"]);
    wait("sibling text", &|| other.get_text().unwrap() == "-+");
    assert_eq!(b.value(), 16.);
    win.widget().destroy();
    Ok(())
}
