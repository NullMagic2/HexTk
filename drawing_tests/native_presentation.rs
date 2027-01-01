//! Run on an isolated display. Observe native handoffs without driving the frame clock manually.
use hex_toolkit::{
    GdkNativeDisplayManager, GdkWindow, Label, OwnedWidget, Spinner, WidgetBox, Window,
    application::ApplicationRuntime, box_layout::BoxOrientation::Vertical,
    gdk_window::NativeFrameCounts, toolkit_init::GtkInitialization, window::WindowType,
};
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn pump(runtime: &ApplicationRuntime, ms: u64) -> Result {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        runtime.main_loop().main_iteration_do(false)?;
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

fn check(name: &str, native: &GdkWindow, before: NativeFrameCounts, animated: bool) {
    let now = native.native_frame_counts();
    let frames = now.frame - before.frame;
    let submitted = now.submissions - before.submissions;
    let presented = now.presentations.zip(before.presentations).map(|(a, b)| a - b);
    assert_eq!(now.presentations.is_some(), before.presentations.is_some());
    println!("{name}: frames={frames} submissions={submitted} presentations={presented:?} uploads={}",
        now.upload_rectangles - before.upload_rectangles);
    assert_eq!(now.duplicate_submissions, before.duplicate_submissions, "{name}");
    assert!(submitted > 0 && submitted <= frames as u64, "{name}");
    if let Some(n) = presented { assert!(n > 0 && n <= submitted, "{name}"); }
    if animated { assert!(submitted >= 2); }
    else { assert_eq!(submitted, 1, "{name}"); }
}

#[test]
#[ignore = "requires an isolated X11 or Wayland display with a stationary pointer"]
fn text_view_pointer_is_relative_to_the_text_window() -> Result {
    use hex_toolkit::{TextView, text_view::TextViewWindowType};

    let runtime = ApplicationRuntime::with_display_manager(&GdkNativeDisplayManager::new());
    let init = GtkInitialization::new(&runtime);
    let mut argv = vec!["pointer".into()];
    let timeout = Duration::from_secs(5);
    assert!(runtime.context().wait_future(init.init_check(&mut argv), timeout)?);
    let win = Window::with_environment(&runtime.window_environment())?;
    win.set_default_size(400, 240);
    let view = TextView::new()?;
    view.set_border_window_size(TextViewWindowType::Left, 30)?;
    view.set_border_window_size(TextViewWindowType::Top, 16)?;
    win.set_child(Some(&OwnedWidget::new(view.clone())))?;
    win.widget().show_all()?;
    pump(&runtime, 350)?;
    let widget = view.get_window(TextViewWindowType::Widget).unwrap();
    let text = view.get_window(TextViewWindowType::Text).unwrap();
    let outer = runtime.context().wait_future(widget.get_pointer(), timeout)??;
    let inner = runtime.context().wait_future(text.get_pointer(), timeout)??;
    assert_eq!((inner.root_x, inner.root_y), (outer.root_x, outer.root_y));
    assert_eq!((outer.x - inner.x, outer.y - inner.y), (30., 16.));
    assert_eq!(text.get_cursor()?.unwrap().name(), Some("text"));
    view.widget().set_sensitive(false)?;
    assert!(text.get_cursor()?.is_none());
    view.widget().set_sensitive(true)?;
    assert_eq!(text.get_cursor()?.unwrap().name(), Some("text"));
    win.widget().destroy();
    Ok(())
}

#[test]
#[ignore = "requires an isolated X11 or Wayland display"]
fn native_presentation() -> Result {
    let runtime = ApplicationRuntime::with_display_manager(&GdkNativeDisplayManager::new());
    let init = GtkInitialization::new(&runtime);
    let mut argv = vec!["presentation".into()];
    assert!(runtime.context().wait_future(init.init_check(&mut argv), Duration::from_secs(5))?);
    let env = runtime.window_environment();
    let win = Window::with_environment(&env)?;
    win.set_default_size(320, 200);
    win.set_accept_focus(false);
    let body = WidgetBox::new(Vertical, 8);
    let label = Label::new("Ready");
    let spinner = Spinner::new();
    body.add(OwnedWidget::new(label.clone()))?;
    body.add(OwnedWidget::new(spinner.clone()))?;
    win.set_child(Some(&OwnedWidget::new(body)))?;
    let idle = Window::with_environment(&env)?;
    idle.set_default_size(180, 90);
    idle.set_accept_focus(false);
    idle.set_child(Some(&OwnedWidget::new(Label::new("Untouched"))))?;
    idle.widget().show_all()?;
    win.widget().show_all()?;
    pump(&runtime, 600)?;
    let main = win.widget().get_window().unwrap();
    let other = idle.widget().get_window().unwrap();
    println!("display={:?} renderer={:?}", win.display_backend(), main.renderer_diagnostics());
    let untouched = other.native_frame_counts();
    let start = main.native_frame_counts();
    println!("initial={start:?} other={untouched:?}");
    for c in [start, untouched] {
        assert!(c.submissions > 0 && c.presentations != Some(0));
    }
    // Wayland read_image exposes only the SHM backing. GPU swapchains there
    // use the render thread completion and the final draw probe below.
    let read = || -> std::result::Result<_, Box<dyn std::error::Error>> {
        if main.native_display().is_wayland() && main.gpu_device_info().is_some() { return Ok(None); }
        let a = spinner.widget().allocation();
        let rect = hex_toolkit::x11::X11WindowGeometry {
            x: a.x.try_into()?, y: a.y.try_into()?, width: a.width.try_into()?, height: a.height.try_into()?,
        };
        Ok(Some(runtime.context().wait_future(main.read_image(rect), Duration::from_secs(2))??.into_pixels()))
    };
    let original = read()?;
    win.widget().queue_draw_area(10, 12, 12, 6)?;
    win.widget().queue_draw_area(180, 120, 10, 8)?;
    pump(&runtime, 200)?;
    check("two clips", &main, start, false);
    let before = main.native_frame_counts();
    if main.gpu_device_info().is_none() {
        assert_eq!(before.upload_rectangles - start.upload_rectangles, 2);
    }
    spinner.start()?;
    pump(&runtime, 300)?;
    check("animation", &main, before, true);
    let running = read()?;
    if original.is_some() { assert!(running != original, "spinner never appeared"); }
    let before = main.native_frame_counts();
    let stopped = Rc::new(Cell::new(false));
    let seen = stopped.clone();
    let weak = spinner.downgrade();
    spinner.widget().connect_draw(move |_| {
        seen.set(weak.upgrade().is_some_and(|s| !s.is_running()));
        false
    })?;
    spinner.stop()?;
    pump(&runtime, 250)?;
    assert!(stopped.get());
    check("stop", &main, before, false);
    assert!(read()? == original, "last frame did not restore the stopped spinner");
    assert_eq!(other.native_frame_counts(), untouched);
    let popup = Window::with_type_environment(WindowType::Popup, &env)?;
    popup.set_transient_for(Some(&win))?;
    popup.set_default_size(150, 76);
    let item = Label::new("Open");
    popup.set_child(Some(&OwnedWidget::new(item.clone())))?;
    let geom = hex_toolkit::x11::X11WindowGeometry { x: 340, y: 100, width: 150, height: 76 };
    let resource = runtime.context().wait_future(hex_toolkit::window::WindowNative::create_popup(
        &popup, &main, geom, hex_toolkit::x11::X11EventMask::DEFAULT), Duration::from_secs(3))??;
    let pop = resource.adapter().native_window();
    runtime.context().wait_future(runtime.event_runtime().unwrap().register_native_window(
        &pop, &popup.widget()), Duration::from_secs(3))??;
    item.widget().show()?;
    popup.widget().size_allocate(hex_toolkit::geometry::GdkRectangle { x: 0, y: 0, width: 150, height: 76 })?;
    popup.widget().show()?;
    runtime.context().wait_future(popup.widget().map(), Duration::from_secs(3))??;
    pump(&runtime, 350)?;
    assert_ne!(main.native_window().id(), pop.native_window().id());
    let before = pop.native_frame_counts();
    assert!(before.submissions > 0);
    let parent = main.native_frame_counts();
    println!("popup={before:?} renderer={:?}", pop.renderer_diagnostics());
    item.set_text("Save")?;
    pump(&runtime, 250)?;
    check("popup", &pop, before, false);
    assert_eq!(main.native_frame_counts().submissions, parent.submissions);
    let counts = || [&main, &other, &pop].map(GdkWindow::native_frame_counts);
    let settled = counts();
    assert!(settled.iter().all(|c| !c.pending));
    item.set_text("Save")?;
    spinner.stop()?;
    pump(&runtime, 350)?;
    assert_eq!(counts(), settled);
    println!("idle 350 ms: no schedules, frames, submissions or presentations");
    for w in [popup, win, idle] {
        if let Some(e) = w.widget().take_frame_error() { return Err(e.into()); }
        if let Some(e) = w.widget().take_native_draw_error() { return Err(e.into()); }
        w.widget().destroy();
    }
    Ok(())
}
