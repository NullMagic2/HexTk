//! Exercise the native picker through the same input and damage paths as other widgets.
use hex_toolkit::{
    ColorFan, ColorEditor, Entry, GdkRgba, OwnedWidget, ResponseId, WidgetState,
    gdk_event::{GdkEvent, GdkEventPayload as P, GdkEventPoint, GdkEventType as E, GdkPointerEvent},
    scaling::ScaleFactor,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
fn canvas(fan: &ColorFan) -> WidgetState {
    OwnedWidget::new(fan.clone()).all_children().unwrap()[0].all_children().unwrap()[0].widget_state()
}
fn sliders(fan: &ColorFan) -> Result<[WidgetState; 2]> {
    let rows = OwnedWidget::new(fan.clone()).all_children()?[2].all_children()?;
    Ok([rows[0].all_children()?[0].widget_state(), rows[1].all_children()?[0].widget_state()])
}
fn click_strip(w: &WidgetState, fraction: f64) {
    let x = f64::from(w.allocation().width) * fraction;
    assert!(send_pointer(w, E::ButtonPress, x, 20.));
    assert!(send_pointer(w, E::ButtonRelease, x, 20.));
}
fn pointer(fan: &ColorFan, kind: E, x: f64, y: f64) -> bool {
    let w = canvas(fan);
    send_pointer(&w, kind, x + f64::from((w.allocation().width - 390) / 2), y)
}
fn send_pointer(w: &WidgetState, kind: E, x: f64, y: f64) -> bool {
    let pointer = GdkPointerEvent { position: GdkEventPoint { x, y }, ..Default::default() };
    let mut ev = GdkEvent::new(kind);
    ev.set_payload(if kind == E::MotionNotify {
        P::Motion { pointer, is_hint: false }
    } else {
        P::Button { pointer, button: 1 }
    })
    .unwrap();
    w.emit_event(&ev, true)
}
fn click(fan: &ColorFan, x: f64, y: f64) {
    assert!(pointer(fan, E::ButtonPress, x, y));
    assert!(pointer(fan, E::ButtonRelease, x, y));
}

#[test]
fn choose_move_and_edit_a_paint_strip() -> Result {
    let a = ColorFan::new()?;
    let d = a.dialog(None)?;
    let win = d.window();
    win.widget().show_all()?;
    win.render_offscreen_surface(440, 570, ScaleFactor::default())?;
    let count = Rc::new(Cell::new(0));
    let log = count.clone();
    a.connect_changed(move |_| log.set(log.get() + 1));
    let blue = a.get_rgba();
    assert_eq!(blue, GdkRgba::parse("#3877cf")?);
    a.set_rgba(blue)?;
    assert_eq!(count.get(), 0);
    assert!(a.set_rgba(GdkRgba { alpha: f64::NAN, ..blue }).is_err());
    click(&a, 195., 220.);
    let grey = a.get_rgba();
    assert_eq!(grey.red, grey.green);
    click(&a, 195., 252.);
    let red = a.get_rgba();
    assert_eq!(red.red, 1.);
    assert!(red.green < 0.1);
    let [light, opacity] = sliders(&a)?;
    click_strip(&opacity, 0.5);
    assert_eq!(a.get_rgba().alpha, 0.5);
    click_strip(&light, 0.);
    assert_eq!(a.get_rgba(), GdkRgba::new(0., 0., 0., 0.5));
    click_strip(&light, 1.);
    assert_eq!(a.get_rgba(), GdkRgba::new(1., 1., 1., 0.5));
    click(&a, 301., 54.);
    assert_eq!(a.get_rgba(), GdkRgba { alpha: 0.5, ..GdkRgba::parse("#b3d5ff")? });
    assert!(pointer(&a, E::ButtonPress, 301., 54.));
    assert!(pointer(&a, E::MotionNotify, 207., 24.));
    assert!(pointer(&a, E::ButtonRelease, 207., 24.));
    click(&a, 207., 24.);
    assert_eq!(a.get_rgba(), GdkRgba { alpha: 0.5, ..GdkRgba::parse("#b3d5ff")? });
    assert!(pointer(&a, E::ButtonPress, 195., 220.));
    assert!(pointer(&a, E::DoubleButtonPress, 195., 220.));
    let ed = a.open_editor()?;
    let children = OwnedWidget::new(ed.get_content_area()).all_children()?;
    let entry = children[0].downcast_ref::<Entry>().unwrap();
    entry.set_text("nope")?;
    ed.response(ResponseId::OK)?;
    assert!(ed.window().widget().is_visible());
    entry.set_text("#11335580")?;
    ed.response(ResponseId::OK)?;
    assert!(!ed.window().widget().is_visible());
    let c = a.get_rgba();
    assert_eq!(c, GdkRgba { alpha: 128. / 255., ..GdkRgba::parse("#113355")? });
    a.open_editor()?;
    entry.set_text("#112233")?;
    ed.response(ResponseId::CANCEL)?;
    assert_eq!(a.get_rgba(), c);
    a.open_editor()?;
    entry.set_text("112233")?;
    ed.response(ResponseId::OK)?;
    assert_eq!(a.get_rgba(), GdkRgba { alpha: c.alpha, ..GdkRgba::parse("#112233")? });
    win.widget().destroy();
    Ok(())
}

use hex_toolkit::{
    GdkFrameClock, Label, WidgetBox,
    box_layout::BoxOrientation::Horizontal,
    geometry::{GdkRectangle, PixelDimensions},
    surface::{CpuSurface, RgbaPixel},
    theme::{StyleEngine, Theme},
    widget::WidgetDrawContext,
};
fn map_visible(obj: &OwnedWidget) -> Result {
    let w = obj.widget_state();
    if w.is_visible() && w.is_child_visible() {
        w.set_mapped(true)?;
        for child in obj.all_children()? {
            map_visible(&child)?;
        }
    }
    Ok(())
}

fn frame_driver<'a>(clock: &'a GdkFrameClock, root: &'a WidgetState) -> impl FnMut() -> Result + 'a {
    let mut time = 0;
    move || {
        for _ in 0..30 {
            time = time.max(clock.get_frame_time()?) + 20_000;
            if !clock.drive_at(time)? {
                return Ok(());
            }
            if let Some(e) = root.take_frame_class_error() {
                return Err(e.into());
            }
            if let Some(e) = root.take_frame_error() {
                return Err(e.into());
            }
        }
        panic!("frame clock did not settle");
    }
}

fn exercise_drag(
    obj: OwnedWidget,
    width: i32,
    height: i32,
    run: impl FnOnce(
        &WidgetState,
        &mut dyn FnMut() -> Result,
        &Cell<usize>,
        &RefCell<Vec<hex_toolkit::geometry::PixelRect>>,
        &RefCell<CpuSurface>,
    ) -> Result,
) -> Result {
    let host = WidgetBox::new(Horizontal, 20);
    let sibling = Label::new("Neighbor");
    host.add(obj)?;
    host.add(OwnedWidget::new(sibling.clone()))?;
    let win = hex_toolkit::Window::new();
    win.set_child(Some(&OwnedWidget::new(host.clone())))?;
    let root = win.widget();
    let style = StyleEngine::new(Theme::light());
    style.bind_context(&root.get_style_context()?);
    root.show_all()?;
    map_visible(&OwnedWidget::new(win.clone()))?;
    let dims = PixelDimensions::new(width as u32, height as u32)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width, height })?;
    let log = Rc::new(RefCell::new(Vec::new()));
    let draw = log.clone();
    root.connect_draw(move |e| {
        draw.borrow_mut().push(e.context.clip);
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        false
    })?;
    let hits = Rc::new(Cell::new(0));
    let ctr = hits.clone();
    sibling.widget().connect_draw(move |_| {
        ctr.set(ctr.get() + 1);
        false
    })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    assert!(hits.get() > 0);
    let result = run(&root, &mut settle, &hits, &log, &pixels);
    root.detach_frame_clock();
    result
}

#[test]
fn drag_only_paints_changed_controls_and_settles() -> Result {
    let a = ColorFan::new()?;
    let [light, opacity] = sliders(&a)?;
    let fan = canvas(&a);
    exercise_drag(OwnedWidget::new(a.clone()), 560, 490, |root, settle, hits, log, pixels| {
        assert!(send_pointer(&opacity, E::ButtonPress, 16., 20.));
        settle()?;
        hits.set(0);
        log.take();
        assert!(send_pointer(&opacity, E::MotionNotify, 149., 20.));
        settle()?;
        let clips = log.take();
        println!("Opacity damage {clips:?}, sibling draws {}", hits.get());
        assert!(!clips.is_empty());
        assert!(clips.iter().all(|r| r.width() < 150 && r.height() < 150));
        assert_eq!(hits.get(), 0);
        assert!(send_pointer(&opacity, E::MotionNotify, 149., 20.));
        assert!(send_pointer(&opacity, E::ButtonRelease, 149., 20.));
        send_pointer(&opacity, E::MotionNotify, 140., 90.);
        a.set_rgba(a.get_rgba())?;
        settle()?;
        assert!(log.take().is_empty());
        let partial = pixels.borrow().pixels().to_vec();
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "stale pixels after opacity drag");
        for (name, w, x, y, step) in [
            ("Lightness", &light, 30., 20., 4.),
            ("Dial", &fan, 188., 201., 1.),
            ("Card", &fan, 207., 24., 0.6),
        ] {
            assert!(send_pointer(w, E::ButtonPress, x, y));
            settle()?;
            hits.set(0);
            log.take();
            let start = std::time::Instant::now();
            let mut input = std::time::Duration::ZERO;
            let mut times = vec![];
            for n in 1..=16 {
                let t = std::time::Instant::now();
                assert!(send_pointer(w, E::MotionNotify, x + step * f64::from(n), y));
                input += t.elapsed();
                settle()?;
                times.push(t.elapsed().as_micros());
            }
            println!("{name} microseconds {times:?}");
            let clips = log.take();
            let area = clips.iter().map(|r| r.width() * r.height()).sum::<u32>();
            println!(
                "{name} {:?} for 16 input/paint cycles, {} clips, {area} px, input {input:?}",
                start.elapsed(),
                clips.len()
            );
            assert!(!clips.is_empty());
            // Include both brush rows in the picker dimensions.
            let picker = a.widget().allocation();
            let budget = (picker.width * picker.height) as u32 / 4;
            assert!(area < 16 * budget, "{name} redrew {area} pixels");
            assert_eq!(hits.get(), 0);
            assert!(send_pointer(w, E::MotionNotify, x + step * 16., y));
            settle()?;
            assert!(log.take().is_empty(), "{name} repainted an unchanged position");
            let frame = pixels.borrow().pixels().to_vec();
            root.queue_draw()?;
            settle()?;
            assert!(frame == pixels.borrow().pixels(), "{name} drag left stale pixels");
            assert!(send_pointer(w, E::ButtonRelease, x + step * 16., y));
            settle()?;
        }
        Ok(())
    })
}

#[test]
fn numeric_fields_and_keyboard_control_the_same_color() -> Result {
    let a = ColorFan::new()?;
    let dialog = a.dialog(None)?;
    let win = dialog.window();
    win.widget().show_all()?;
    win.render_offscreen_surface(440, 570, ScaleFactor::default())?;
    let body = OwnedWidget::new(a.clone()).all_children()?;
    let fan = body[0].all_children()?;
    let rows = body[2].all_children()?;
    for (col, value) in [(&rows[0], "50%"), (&fan[1], "120°"), (&rows[1], "37%")] {
        let children = col.all_children()?;
        let field = children[1].downcast_ref::<Entry>().unwrap();
        field.set_text(value)?;
        field.activate()?;
        assert_eq!(field.get_text()?, value);
    }
    let green = a.get_rgba();
    assert!(green.green > green.blue && green.green > green.red);
    assert_eq!(green.alpha, 0.37);
    let mut event = GdkEvent::new(E::KeyPress);
    event.set_payload(P::Key {
        keyval: hex_toolkit::keysym::keyval_from_name("Right"),
        hardware_keycode: 0,
        group: 0,
        state: 0,
        time: 100,
        text: vec![],
        is_modifier: false,
    })?;
    assert!(canvas(&a).emit_event(&event, true));
    assert_ne!(green, a.get_rgba());
    assert_eq!(a.get_rgba().alpha, 0.37);
    win.widget().destroy();
    Ok(())
}

#[test]
fn changed_strips_match_a_fresh_render() -> Result {
    let a = ColorFan::new()?;
    let dialog = a.dialog(None)?;
    let win = dialog.window();
    let render = |scale| win.render_offscreen_surface(440, 570, scale);
    render(ScaleFactor::default())?;
    let verify = || -> Result {
        let updated = render(ScaleFactor::default())?;
        // Changing the scale discards cached art. Compare with a cold render.
        render(ScaleFactor::new(3, 2)?)?;
        let fresh = render(ScaleFactor::default())?;
        assert!(updated.pixels() == fresh.pixels(), "a strip left stale pixels in the fan");
        Ok(())
    };
    for color in ["#8541aa", "#ffffff", "#000000", "#3877cf"] {
        a.set_rgba(GdkRgba::parse(color)?)?;
        verify()?;
    }
    assert!(pointer(&a, E::ButtonPress, 301., 54.));
    for x in [287., 106.] {
        assert!(pointer(&a, E::MotionNotify, x, 54.));
        verify()?;
    }
    assert!(pointer(&a, E::ButtonRelease, 106., 54.));
    verify()?;
    win.widget().destroy();
    Ok(())
}

#[test]
fn gpu_reuses_strip_and_dial_textures() -> Result {
    use hex_toolkit::gpu::{GpuDrawList, GpuDrawOp, QuadPixels};
    use std::sync::Arc;
    let a = ColorFan::new()?;
    let d = a.dialog(None)?;
    let w = d.window();
    let scale = ScaleFactor::default();
    let pixels = w.render_offscreen_surface(440, 570, scale)?;
    let dim = pixels.dimensions();
    let target = Rc::new(RefCell::new(pixels));
    let parts = [canvas(&a), sliders(&a)?[0].clone(), sliders(&a)?[1].clone()];
    let draw = || -> Result<_> {
        let gpu = Rc::new(RefCell::new(GpuDrawList::new(dim.width(), dim.height(), dim.bounds())));
        for c in &parts {
            c.draw_checked(
                &WidgetDrawContext::new(target.clone(), dim.bounds())
                    .with_direct_surface(true)
                    .with_gpu_list(gpu.clone()),
            )?;
        }
        let images = gpu
            .borrow()
            .ops
            .iter()
            .filter_map(|op| match op {
                GpuDrawOp::ImageQuad { pixels: QuadPixels::Shared { image, .. }, .. } => Some(image.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        Ok(images)
    };
    let initial = draw()?;
    click_strip(&parts[2], 0.5);
    let changed = draw()?;
    let reused = initial.iter().filter(|i| changed.iter().any(|j| Arc::ptr_eq(i, j))).count();
    println!("{} shared images, {reused} reused", changed.len());
    assert_eq!(reused, changed.len(), "opacity motion should only translate the handle");
    assert!(reused >= 19);
    w.widget().destroy();
    Ok(())
}

#[test]
fn editor_drags_settle_without_redrawing_neighbors() -> Result {
    let editor = ColorEditor::new()?;
    editor.set_rgba(GdkRgba::parse("#3877CF")?)?;
    let obj = OwnedWidget::new(editor);
    let rows = obj.all_children()?;
    let wheel = rows[0].all_children()?[0].widget_state();
    let strip = rows[1].all_children()?[1].all_children()?[0].widget_state();
    exercise_drag(obj, 700, 510, |root, settle, hits, log, pixels| {
        for (name, w, x, y, step) in [
            ("Opacity", &strip, 100., 26., 4.),
            ("Disc", &wheel, 120., 115., 2.),
            ("Hue", &wheel, 135., 26., 2.),
        ] {
            assert!(send_pointer(w, E::ButtonPress, x, y));
            settle()?;
            hits.set(0);
            log.take();
            let start = std::time::Instant::now();
            let mut input = std::time::Duration::ZERO;
            let mut times = vec![];
            for n in 1..=16 {
                let t = std::time::Instant::now();
                assert!(send_pointer(w, E::MotionNotify, x + step * f64::from(n), y));
                input += t.elapsed();
                settle()?;
                times.push(t.elapsed().as_micros());
            }
            println!("{name} microseconds {times:?}");
            let clips = log.take();
            let area = clips.iter().map(|r| r.width() * r.height()).sum::<u32>();
            println!(
                "{name} {:?} for 16 input/paint cycles, {} clips, {area} px, input {input:?}",
                start.elapsed(),
                clips.len()
            );
            assert!(!clips.is_empty());
            // Keep the average drag update below a third of the editor.
            assert!(area < 16 * 504 * 450 / 3, "{name} redrew {area} pixels");
            assert_eq!(hits.get(), 0);
            assert!(send_pointer(w, E::MotionNotify, x + step * 16., y));
            settle()?;
            assert!(log.take().is_empty(), "{name} repainted an unchanged position");
            let frame = pixels.borrow().pixels().to_vec();
            root.queue_draw()?;
            settle()?;
            assert!(frame == pixels.borrow().pixels(), "{name} drag left stale pixels");
            assert!(send_pointer(w, E::ButtonRelease, x + step * 16., y));
            settle()?;
        }
        Ok(())
    })
}

#[test]
fn editor_exact_color_channels_opacity_and_cancel() -> Result {
    use hex_toolkit::{SlidingController, SpinButton};
    let editor = ColorEditor::new()?;
    let original = GdkRgba::parse("#ffcc00")?;
    editor.set_rgba(original)?;
    let dialog = editor.dialog(None)?;
    let win = dialog.window();
    win.widget().show_all()?;
    win.render_offscreen_surface(546, 594, ScaleFactor::default())?;
    let rows = OwnedWidget::new(editor.clone()).all_children()?;
    let controls = rows[0].all_children()?[1].all_children()?;
    let hex = controls[1].downcast_ref::<Entry>().unwrap();
    let opacity = rows[1].all_children()?[1].all_children()?;
    let strip = opacity[0].widget_state();
    let percent = opacity[1].downcast_ref::<Entry>().unwrap();
    hex.set_text("#3877CF99")?;
    hex.activate()?;
    assert_eq!(editor.get_rgba(), GdkRgba { alpha: 0.6, ..GdkRgba::parse("#3877CF")? });
    assert_eq!(percent.get_text()?, "60%");
    let red = controls[3].all_children()?;
    let spin = red[1].downcast_ref::<SpinButton>().unwrap();
    assert_eq!(spin.value(), 56.);
    spin.set_value(0.)?;
    assert_eq!(hex.get_text()?, "#0077CF99");
    let mode = controls[2].downcast_ref::<SlidingController>().unwrap();
    mode.select(&mode.shell().items()[1])?;
    assert_eq!(spin.range().1, 360.);
    assert_eq!(hex.get_text()?, "#0077CF99");
    for (x, alpha) in [(0., 1.), (f64::from(strip.allocation().width), 0.)] {
        assert!(send_pointer(&strip, E::ButtonPress, x, 26.));
        assert!(send_pointer(&strip, E::ButtonRelease, x, 26.));
        assert_eq!(editor.get_rgba().alpha, alpha);
    }
    percent.set_text("38%")?;
    percent.activate()?;
    assert_eq!(editor.get_rgba().alpha, 0.38);
    editor.set_use_alpha(false)?;
    assert!(!rows[1].widget_state().is_visible());
    assert_eq!(editor.get_rgba().alpha, 1.);
    editor.set_use_alpha(true)?;
    assert_eq!(editor.get_rgba().alpha, 0.38);
    dialog.response(ResponseId::CANCEL)?;
    assert_eq!(editor.get_rgba(), original);
    win.widget().destroy();
    Ok(())
}

#[test]
fn fan_exact_chip_and_mirrored_opacity() -> Result {
    let fan = ColorFan::new()?;
    let dialog = fan.dialog(None)?;
    let win = dialog.window();
    win.widget().show_all()?;
    let body = OwnedWidget::new(fan.clone()).all_children()?;
    let sample = body[0].all_children()?[2].all_children()?;
    let chip = sample[0].widget_state();
    let hex = sample[1].downcast_ref::<Entry>().unwrap();
    let [light, opacity] = sliders(&fan)?;
    let render = || win.render_offscreen_surface(440, 570, ScaleFactor::default());
    render()?;
    let top = light.allocation();
    let bottom = opacity.allocation();
    assert_eq!(bottom.y - top.y - top.height, 16);
    assert_eq!((bottom.x, bottom.width), (top.x, top.width));
    for (pos, value) in [(1., 0.), (0., 1.), (0.5, 0.5)] {
        click_strip(&opacity, pos);
        assert_eq!(fan.get_rgba().alpha, value);
        assert_eq!(hex.get_text()?, "#3877CF");
        let image = render()?;
        let a = chip.allocation();
        for dx in [-30, 0, 30] {
            let index = (a.y + a.height / 2) * 440 + a.x + a.width / 2 + dx;
            assert_eq!(image.pixels()[index as usize], RgbaPixel::new(56, 119, 207, 255));
        }
    }
    for (key, value) in [("Right", 0.49), ("Left", 0.5), ("End", 0.), ("Home", 1.)] {
        let mut event = GdkEvent::new(E::KeyPress);
        event.set_payload(P::Key {
            keyval: hex_toolkit::keysym::keyval_from_name(key),
            hardware_keycode: 0,
            group: 0,
            state: 0,
            time: 1,
            text: vec![],
            is_modifier: false,
        })?;
        assert!(opacity.emit_event(&event, true));
        assert_eq!(fan.get_rgba().alpha, value);
    }
    fan.set_rgba(GdkRgba::parse("#A503E2")?)?;
    assert_eq!(hex.get_text()?, "#A503E2");
    win.widget().destroy();
    Ok(())
}

#[test]
#[ignore = "uses xdotool on an isolated X11 display"]
fn native_brush_and_sample_input() -> Result {
    use hex_toolkit::{
        GdkNativeDisplayManager, Window, application::ApplicationRuntime, toolkit_init::GtkInitialization,
    };
    use std::time::{Duration, Instant};

    let manager = GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    let mut args = vec!["color-fan-test".into()];
    assert!(runtime.context().wait_future(init.init_check(&mut args), timeout)?);
    let fan = ColorFan::new()?;
    let win = Window::with_environment(&runtime.window_environment())?;
    win.set_default_size(546, 550);
    win.set_child(Some(&OwnedWidget::new(fan.clone())))?;
    let [light, opacity] = sliders(&fan)?;
    let sample = OwnedWidget::new(fan.clone()).all_children()?[0].all_children()?[2].all_children()?;
    let chip = sample[0].downcast_ref::<hex_toolkit::ColorSwatch>().unwrap();
    let activated = Rc::new(Cell::new(false));
    let flag = activated.clone();
    chip.connect_activated(move |_| flag.set(true));
    win.widget().show_all()?;
    let wait = |what: &str, ready: &dyn Fn() -> bool| -> Result {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < timeout, "timed out waiting for {what}");
            runtime.main_loop().main_iteration_do(false)?;
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    };
    wait("mapping", &|| opacity.get_mapped() && chip.widget().get_mapped())?;
    let id = win.widget().get_window().unwrap().native_window().id().to_string();
    let click = |widget: &WidgetState, fraction: f64| -> Result {
        let a = widget.allocation();
        let x = a.x + (f64::from(a.width) * fraction) as i32;
        let y = a.y + a.height / 2;
        assert!(
            std::process::Command::new("xdotool")
                .args(["mousemove", "--window", &id, &x.to_string(), &y.to_string(), "click", "1"])
                .status()?
                .success()
        );
        Ok(())
    };
    click(&opacity, 0.5)?;
    wait("opacity", &|| (fan.get_rgba().alpha - 0.5).abs() < 0.01)?;
    click(&light, 0.02)?;
    wait("lightness", &|| fan.get_rgba().blue == 0.)?;
    click(&chip.widget(), 0.5)?;
    wait("sample activation", &|| activated.get())?;
    win.widget().destroy();
    Ok(())
}
