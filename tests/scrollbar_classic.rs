use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload as P, GdkEventPoint, GdkEventType as E, GdkPointerEvent,
};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::theme::{StyleEngine, Theme};
use hex_toolkit::{
    Adjustment, Scrollbar, Window, box_layout::BoxOrientation, widget_object::OwnedWidget,
};

fn bar(vertical: bool) -> Scrollbar {
    let adj = Adjustment::new(40., 0., 100., 2., 20., 20.).unwrap();
    Scrollbar::new(
        if vertical {
            BoxOrientation::Vertical
        } else {
            BoxOrientation::Horizontal
        },
        Some(adj),
    )
    .unwrap()
}
fn attach(win: &Window, b: &Scrollbar, theme: Theme) -> StyleEngine {
    let engine = StyleEngine::new(theme);
    win.set_child(Some(&OwnedWidget::new(b.clone()))).unwrap();
    engine.bind_context(&b.widget().get_style_context().unwrap());
    win.widget().show_all().unwrap();
    engine
}
fn key(b: &Scrollbar, name: &str) -> bool {
    key_event(&b.widget(), name, 0)
}
fn key_event(w: &hex_toolkit::widget::WidgetState, name: &str, state: u32) -> bool {
    let mut ev = GdkEvent::new(E::KeyPress);
    ev.set_payload(P::Key {
        keyval: hex_toolkit::keysym::keyval_from_name(name),
        hardware_keycode: 0,
        group: 0,
        state,
        time: 100,
        text: vec![],
        is_modifier: false,
    })
    .unwrap();
    w.emit_event(&ev, true)
}
fn wheel(w: &hex_toolkit::widget::WidgetState, state: u32, smooth: bool) -> bool {
    use hex_toolkit::gdk_event::GdkScrollDirection;
    let mut ev = GdkEvent::new(E::Scroll);
    ev.set_payload(P::Scroll {
        pointer: GdkPointerEvent { state, ..Default::default() },
        direction: if smooth { GdkScrollDirection::Smooth } else { GdkScrollDirection::Down },
        delta: GdkEventPoint { x: 0., y: 0.5 },
        is_stop: false,
    }).unwrap();
    w.emit_event(&ev, true)
}
#[test]
fn standalone_wheel_uses_step_without_page_and_stops_at_limit() {
    let adj = Adjustment::new(4., 0., 10., 2., 4., 0.).unwrap();
    let b = Scrollbar::new(BoxOrientation::Vertical, Some(adj.clone())).unwrap();
    b.widget().show_all().unwrap();
    assert!(wheel(&b.widget(), 0, false));
    assert_eq!(adj.get_value(), 6.);
    assert!(wheel(&b.widget(), 0, true));
    assert_eq!(adj.get_value(), 7.);
    assert!(key(&b, "End"));
    assert!(!wheel(&b.widget(), 0, false));
}
#[test]
fn scrolled_window_routes_default_input_to_scrollable_axes() {
    use hex_toolkit::{ScrolledWindow, accelerator::ACCEL_SHIFT};
    let h = Adjustment::new(0., 0., 100., 2., 20., 20.).unwrap();
    let v = Adjustment::new(0., 0., 100., 2., 20., 20.).unwrap();
    let sw = ScrolledWindow::new_with_adjustments(Some(h.clone()), Some(v.clone())).unwrap();
    let w = sw.widget();
    w.show_all().unwrap();
    assert!(key_event(&w, "Right", 0));
    assert!(key_event(&w, "Page_Down", 0));
    assert_eq!((h.get_value(), v.get_value()), (2., 20.));
    assert!(!key_event(&w, "End", ACCEL_SHIFT));
    assert!(wheel(&w, 0, false));
    assert!(v.get_value() > 20.);
    assert_eq!(h.get_value(), 2.);
    let y = v.get_value();
    assert!(wheel(&w, ACCEL_SHIFT, false));
    assert!(h.get_value() > 2.);
    assert_eq!(v.get_value(), y);

    let horizontal = ScrolledWindow::new_with_adjustments(Some(h.clone()), None).unwrap();
    let w = horizontal.widget();
    w.show_all().unwrap();
    assert!(key_event(&w, "Home", 0));
    assert_eq!(h.get_value(), 0.);
    assert!(wheel(&w, 0, false));
    let x = h.get_value();
    assert!(x > 0.);
    assert!(wheel(&w, 0, true));
    assert!(h.get_value() > x);
    assert!(key_event(&w, "End", 0));
    assert_eq!(h.get_value(), 80.);
}
fn hover(b: &Scrollbar, x: f64, y: f64) {
    let mut ev = GdkEvent::new(E::MotionNotify);
    ev.set_payload(P::Motion {
        pointer: GdkPointerEvent {
            position: GdkEventPoint { x, y },
            ..Default::default()
        },
        is_hint: false,
    })
    .unwrap();
    b.widget().emit_event(&ev, true);
}
#[test]
fn both_axes_support_arrows_pages_limits_and_inversion() {
    for vertical in [false, true] {
        let b = bar(vertical);
        b.widget().show_all().unwrap();
        for (k, expected) in [
            ("Home", 0.),
            (if vertical { "Down" } else { "Right" }, 2.),
            ("Page_Down", 22.),
            ("End", 80.),
            ("Page_Up", 60.),
            (if vertical { "Up" } else { "Left" }, 58.),
        ] {
            assert!(key(&b, k), "key {k}");
            assert_eq!(b.adjustment().get_value(), expected, "key {k}");
        }
        b.set_inverted(true);
        assert!(key(&b, "Page_Down"));
        assert_eq!(b.adjustment().get_value(), 38.);
    }
}
#[test]
fn proportional_thumb_hover_and_hit_area() {
    for dark in [false, true] {
        for vertical in [false, true] {
            let win = Window::new();
            let b = bar(vertical);
            let _engine = attach(&win, &b, if dark { Theme::dark() } else { Theme::light() });
            let dims = |a, c| if vertical { (c, a) } else { (a, c) };
            let (w, h) = dims(236u32, 18u32);
            let (req, _) = b.widget().get_preferred_size().unwrap();
            assert_eq!(
                (req.width, req.height),
                if vertical { (18, 62) } else { (62, 18) }
            );
            for scale in [1, 2] {
                let render = || {
                    use hex_toolkit::{
                        geometry::{GdkRectangle, PixelDimensions},
                        surface::{CpuSurface, RgbaPixel},
                        widget::WidgetDrawContext,
                    };
                    b.widget()
                        .size_allocate(GdkRectangle {
                            x: 0,
                            y: 0,
                            width: w as i32,
                            height: h as i32,
                        })
                        .unwrap();
                    let target = std::rc::Rc::new(std::cell::RefCell::new(
                        CpuSurface::new(
                            PixelDimensions::new(w * scale, h * scale).unwrap(),
                            RgbaPixel::TRANSPARENT,
                        )
                        .unwrap(),
                    ));
                    let ctx = WidgetDrawContext::new(
                        target.clone(),
                        PixelDimensions::new(w, h).unwrap().bounds(),
                    )
                    .with_scale(ScaleFactor::new(scale, 1).unwrap())
                    .unwrap()
                    .with_direct_surface(true);
                    b.widget().draw_checked(&ctx).unwrap();
                    target.borrow().clone()
                };
                let at = |pic: &hex_toolkit::surface::CpuSurface, a, u| {
                    let (x, y) = dims(a, u);
                    pic.pixels()[((y * scale * w * scale) + (x * scale)) as usize]
                };
                let pointer = |a, c| {
                    let (x, y) = dims(a, c);
                    hover(&b, x as f64, y as f64);
                };
                pointer(35, 9);
                let pic = render();
                let idle = at(&pic, 118, 9);
                let rail = at(&pic, 35, 9);
                assert_ne!(idle, rail);
                assert_eq!((0..18).filter(|&u| at(&pic, 118, u) == idle).count(), 8);
                assert_eq!((18..218).filter(|&a| at(&pic, a, 9) != rail).count(), 40);
                pointer(118, 1);
                let over = render();
                let hot = at(&over, 118, 9);
                assert_ne!(hot, idle);
                assert_eq!((0..18).filter(|&u| at(&over, 118, u) == hot).count(), 10);
                assert_eq!(at(&over, 35, 9), rail);
                assert_eq!(b.adjustment().get_value(), 40.);
                assert_eq!(b.widget().get_preferred_size().unwrap().0, req);
            }
            win.widget().destroy();
        }
    }
}
#[test]
#[ignore = "uses xdotool on an isolated X11 display"]
fn native_scrollbar_input() {
    use hex_toolkit::application::ApplicationRuntime;
    use hex_toolkit::toolkit_init::GtkInitialization;

    use std::time::{Duration, Instant};

    let manager = hex_toolkit::GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    let mut args = vec!["scrollbar-test".into()];
    assert!(
        runtime
            .context()
            .wait_future(init.init_check(&mut args), timeout)
            .unwrap()
    );
    let win = hex_toolkit::Window::with_environment(&runtime.window_environment()).unwrap();
    win.set_accept_focus(false); // Xvfb has no window manager to grant focus.
    win.set_default_size(236, 18);
    let b = bar(false);
    let _engine = attach(&win, &b, Theme::light());
    let wait = |what: &str, condition: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < timeout,
                "timed out waiting for {what}, value {}",
                b.adjustment().get_value()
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
    let value = || b.adjustment().get_value();
    run(&["mousemove", "--window", &id, "227", "9", "click", "1"]);
    wait("forward step", &|| value() == 42.);
    run(&["mousemove", "--window", &id, "9", "9", "click", "1"]);
    wait("backward step", &|| value() == 40.);
    run(&["mousemove", "--window", &id, "190", "9", "click", "1"]);
    wait("page forward", &|| value() == 60.);
    run(&["mousemove", "--window", &id, "45", "9", "click", "1"]);
    wait("page back", &|| value() == 40.);
    run(&["mousemove", "--window", &id, "118", "2", "mousedown", "1"]);
    wait("thumb press", &|| {
        b.widget()
            .get_style_context()
            .unwrap()
            .has_class("dragging")
    });
    run(&["mousemove", "--window", &id, "178", "2"]);
    wait("thumb drag", &|| value() > 60. && value() < 80.);
    run(&["mousemove", "--window", &id, "232", "2"]);
    wait("upper limit", &|| value() == 80.);
    run(&["mouseup", "1"]);
    wait("release", &|| {
        !b.widget()
            .get_style_context()
            .unwrap()
            .has_class("dragging")
    });
    run(&["click", "4"]);
    wait("wheel", &|| value() < 80.);
    run(&["windowfocus", &id]);
    run(&["key", "Home"]);
    wait("Home", &|| value() == 0.);
    run(&["key", "Right"]);
    wait("Right", &|| value() == 2.);
    win.widget().destroy();
}

#[test]
fn text_view_shares_both_axes_and_releases_scrollbars_when_content_fits()
-> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::{
        TextView, scrolled_window::ScrolledWindow, text_attributes::TextAttributeWrap,
    };
    let win = Window::new();
    let view = TextView::new()?;
    let buffer = view.get_buffer();
    let scroll = ScrolledWindow::new()?;
    scroll.set_overlay_scrolling(false)?;
    scroll.add(OwnedWidget::new(view.clone()))?;
    win.set_child(Some(&OwnedWidget::new(scroll.clone())))?;
    win.widget().show_all()?;
    let h = scroll.hscrollbar();
    let v = scroll.vscrollbar();
    assert!(view.get_hadjustment().same_owner(&h.adjustment()));
    assert!(view.get_vadjustment().same_owner(&v.adjustment()));
    let visibility = || -> Result<_, Box<dyn std::error::Error>> {
        win.render_offscreen_surface(320, 160, ScaleFactor::default())?;
        Ok((h.widget().is_child_visible(), v.widget().is_child_visible()))
    };
    buffer.set_text("One line")?;
    assert_eq!(visibility()?, (false, false));
    buffer.set_text(&"Line of text\n".repeat(20))?;
    assert_eq!(visibility()?, (false, true));
    assert_eq!(view.get_wrap_mode(), TextAttributeWrap::WordCharacter);
    buffer.set_text(&"A long line of text. ".repeat(10))?;
    assert!(!visibility()?.0);
    view.set_wrap_mode(TextAttributeWrap::None)?;
    assert_eq!(visibility()?, (true, false));
    buffer.set_text(&("Line of text\n".repeat(20) + &"A long line of text. ".repeat(10)))?;
    assert_eq!(visibility()?, (true, true));
    let start = view.get_visible_rect()?;
    h.set_value(48.)?;
    v.set_value(70.)?;
    assert_eq!(visibility()?, (true, true));
    let scrolled = view.get_visible_rect()?;
    assert_eq!((scrolled.x - start.x, scrolled.y - start.y), (48, 70));
    view.set_wrap_mode(TextAttributeWrap::WordCharacter)?;
    buffer.set_text("Short again")?;
    assert_eq!(visibility()?, (false, false));
    assert_eq!(
        (h.adjustment().get_value(), v.adjustment().get_value()),
        (0., 0.)
    );
    win.widget().destroy();
    Ok(())
}
