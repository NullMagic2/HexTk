//! Native Classic controls. HEXTK_CAPTURE_BUTTONS_DIR saves the offscreen gallery.
use hex_toolkit::{
    ComboBoxText, HSeparator, LockButton, MainContext, MenuButton, ModelButton,
    ModelButtonRole as Role, ModelButtonValue as Value, OwnedWidget, Permission,
    PermissionAction, PermissionBackend, PermissionFuture, PermissionState, PopoverMenu, Window,
    box_layout::BoxOrientation::{Horizontal, Vertical},
    color::RgbProfile,
    entry::Entry,
    gdk_desktop::{GdkDisplay, GdkScreen},
    geometry::PixelDimensions,
    grid::{Grid, GridAttachment},
    image::{Image, load_image_file_pixels},
    png::{PngDecodeOptions, PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    surface::CpuSurface,
    theme::{StyleEngine, Theme, set_theme},
    widget::{Label, WidgetStateFlags},
    widget_box::WidgetBox,
    widget_layout::WidgetLayoutAxis,
};
use std::{path::Path, rc::Rc};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn bind(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result {
    obj.widget_state().get_style_context()?.set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(&child, screen, env)?;
    }
    Ok(())
}

fn prepare(win: &Window, theme: Theme) -> Result {
    let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
    let env = win.environment().style_environment();
    StyleEngine::new(theme).bind_screen(&env, &screen);
    bind(&OwnedWidget::new(win.clone()), &screen, &env)?;
    win.widget().show_all()?;
    Ok(())
}

fn capture(win: &Window, name: &str, width: u32, height: u32, scale: u32)
    -> std::result::Result<CpuSurface, Box<dyn std::error::Error>>
{
    let frame = win.render_offscreen_surface(width, height, ScaleFactor::new(scale, 1)?)?;
    if let Some(dir) = std::env::var_os("HEXTK_CAPTURE_BUTTONS_DIR") {
        let png = encode_png_rgba(frame.dimensions(), frame.pixels(), RgbProfile::Srgb, PngEncodeOptions::default())?;
        std::fs::write(Path::new(&dir).join(format!("{name}-{scale}x.png")), png.bytes())?;
    }
    Ok(frame)
}

// Check ink on the actual surface. Allocation and accessibility can both succeed
// even when the page is clipped or its label is painted outside the frame.
fn check_ink(frame: &CpuSurface, scale: u32, x: i32, y: i32, w: i32, h: i32) {
    let at = |x, y| frame.pixel(x as u32, y as u32).unwrap().green;
    let s = scale as i32;
    let bg = at(x*s, y*s);
    let rows = (y*s..(y+h)*s).filter(|&j| {
        (x*s..(x+w)*s).any(|i| bg.abs_diff(at(i,j)) > 90)
    }).count();
    assert!(rows >= (9*scale) as usize, "missing or clipped ink at {x},{y} ({rows} rows)");
}

struct TestPermission;

fn access(allowed: bool) -> PermissionState {
    PermissionState { allowed, can_acquire: !allowed, can_release: allowed }
}

impl PermissionBackend for TestPermission {
    fn request(&self, action: PermissionAction) -> PermissionFuture {
        Box::pin(async move { Ok(access(action == PermissionAction::Acquire)) })
    }
}

fn account_settings(mode: &str, theme: Theme) -> Result {
    let context = MainContext::new();
    let permission = Permission::new(access(false), Rc::new(TestPermission));
    let lock = LockButton::new(&context, Some(&permission))?;
    let win = Window::new();
    win.install_base_header_bar(Some("Account settings"), true)?;
    let root = WidgetBox::new(Vertical, 15);
    root.widget().set_margin_top(20);
    root.widget().set_margin_start(24);
    root.widget().set_margin_end(24);
    root.widget().set_margin_bottom(24);
    let head = WidgetBox::new(Horizontal, 12);
    let title = Label::new("System access");
    title.widget().get_style_context()?.add_class("title")?;
    title.set_xalign(0.0);
    head.pack_start(OwnedWidget::new(title), true, true, 0)?;
    head.pack_end(OwnedWidget::new(lock.clone()), false, false, 0)?;
    root.pack_start(OwnedWidget::new(head), false, true, 0)?;
    root.pack_start(OwnedWidget::new(HSeparator::new()), false, true, 0)?;
    let grid = Grid::new();
    grid.set_column_spacing(16);
    grid.set_row_spacing(14);
    let name = Entry::new("Alex García")?;
    let kind = ComboBoxText::new()?;
    kind.append_text("Administrator")?;
    kind.append_text("Standard")?;
    kind.set_active(Some(0))?;
    for (i, (text, obj)) in [
        ("Full name", OwnedWidget::new(name.clone())),
        ("Account type", OwnedWidget::new(kind.clone())),
    ].into_iter().enumerate() {
        let caption = Label::new(text);
        caption.set_xalign(0.0);
        obj.widget_state().set_expand(WidgetLayoutAxis::Horizontal, true)?;
        obj.widget_state().set_size_request(-1, 38);
        grid.attach_object(OwnedWidget::new(caption), GridAttachment::new(0, i as i32, 1, 1)?)?;
        grid.attach_object(obj, GridAttachment::new(1, i as i32, 1, 1)?)?;
    }
    let fields = [name.widget().clone(), kind.widget().clone()];
    for field in &fields {
        field.set_sensitive(permission.state().allowed)?;
    }
    permission.connect_changed(move |state| {
        for field in &fields {
            field.set_sensitive(state.allowed).unwrap();
        }
    });
    root.pack_start(OwnedWidget::new(grid), false, true, 0)?;
    win.set_child(Some(&OwnedWidget::new(root)))?;
    prepare(&win, theme)?;
    let accessible = lock.widget().get_accessible()?;
    let caption = lock.button().caption_label().unwrap();
    let mut width = None;
    for (allowed, label) in [(false, "Unlock"), (true, "Lock")] {
        assert_eq!(permission.state().allowed, allowed);
        assert_eq!(name.widget().is_effectively_sensitive(), allowed);
        assert_eq!(kind.widget().is_effectively_sensitive(), allowed);
        assert_eq!(accessible.get_name().as_deref(), Some(label));
        assert_eq!(caption.text(), label);
        assert!(lock.widget().is_visible() && lock.widget().is_sensitive());
        for scale in [1, 2] {
            let frame = capture(&win, &format!("LockButton-{mode}-{label}"), 460, 270, scale)?;
            let a = lock.widget().allocation();
            let i = lock.image().widget().allocation();
            assert_eq!(*width.get_or_insert(a.width), a.width);
            assert_eq!(lock.button().label(), label);
            check_ink(&frame, scale, i.x, i.y, i.width, i.height);
            check_ink(&frame, scale, i.x + i.width + 2, a.y + 6, 46, a.height - 12);
        }
        lock.button().clicked()?;
        context.iteration()?;
        assert!(lock.take_error().is_none());
    }
    assert!(!permission.state().allowed);
    // Replacing the binding must cancel a pending unlock on the old permission.
    lock.button().clicked()?;
    lock.set_permission(None)?;
    context.iteration()?;
    assert!(!permission.state().allowed);
    lock.set_permission(Some(&permission))?;
    permission.update(PermissionState::default());
    assert!(lock.widget().is_visible() && !lock.widget().is_sensitive());
    lock.set_permission(None)?;
    win.widget().show_all()?;
    assert!(!lock.widget().is_visible());
    win.widget().destroy();
    Ok(())
}

fn photo_viewer(mode: &str, theme: Theme) -> Result {
    let win = Window::new();
    win.install_base_header_bar(Some("Ocaso.png"), true)?;
    let body = WidgetBox::new(Vertical, 6);
    let toolbar = WidgetBox::new(Horizontal, 12);
    toolbar.widget().set_margin_start(16);
    toolbar.widget().set_margin_end(12);
    toolbar.widget().set_margin_top(8);
    let ink = theme.palette.text.primary.to_css();
    let icon = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">
        <g fill="none" stroke="{ink}" stroke-width="1.4" stroke-linejoin="round">
        <rect x="1" y="3" width="18" height="14" rx="1"/>
        <circle cx="6" cy="8" r="1.4"/><path d="M4 17l8-8 7 7"/></g></svg>"#);
    let pixels = hex_toolkit::svg::SvgDocument::parse(icon.as_bytes())?.render(40, 40, None)?;
    let picture = Image::new_from_scaled_pixels(pixels.into(), PixelDimensions::new(20, 20)?)?;
    toolbar.pack_start(OwnedWidget::new(picture), false, false, 0)?;
    let title = Label::new("Image viewer");
    title.set_xalign(0.0);
    toolbar.pack_start(OwnedWidget::new(title), true, true, 0)?;
    let view = MenuButton::new();
    view.set_caption("View")?;
    view.widget().set_size_request(120, 38);
    toolbar.pack_end(OwnedWidget::new(view.clone()), false, true, 0)?;
    body.pack_start(OwnedWidget::new(toolbar), false, true, 0)?;
    let image = if std::env::var_os("HEXTK_CAPTURE_BUTTONS_DIR").is_some() {
        let photo = load_image_file_pixels(Path::new("apps/hexface/assets/verano/ocaso.png"), PngDecodeOptions::pixbuf())?;
        Image::new_from_scaled_pixels(photo, PixelDimensions::new(496, 279)?)?
    } else {
        let placeholder = Image::new();
        placeholder.widget().set_size_request(496, 279);
        placeholder
    };
    body.pack_start(OwnedWidget::new(image), false, true, 0)?;
    win.set_child(Some(&OwnedWidget::new(body)))?;

    let pop = PopoverMenu::new()?;
    pop.set_transitions_enabled(false)?;
    let rows = WidgetBox::new(Vertical, 0);
    rows.widget().set_size_request(216, -1);
    let mut buttons = Vec::new();
    for (i, (text, role, checked)) in [
        ("Fit to window", Role::Radio, true),
        ("Actual size", Role::Radio, false),
        ("Show toolbar", Role::Check, true),
        ("Rotate", Role::Normal, false),
        ("Full screen", Role::Normal, false),
    ].into_iter().enumerate() {
        if i == 2 || i == 3 {
            rows.pack_start(OwnedWidget::new(HSeparator::new()), false, true, 0)?;
        }
        let row = ModelButton::new()?;
        row.set_property("text", Value::Text(Some(text.to_owned())))?;
        row.set_property("role", Value::Role(role))?;
        row.set_property("active", Value::Bool(checked))?;
        rows.pack_start(OwnedWidget::new(row.clone()), false, true, 0)?;
        buttons.push(row);
    }
    buttons[3].set_property("menu-name", Value::Text(Some("rotate".into())))?;
    pop.add(OwnedWidget::new(rows))?;
    let back = ModelButton::new()?;
    back.set_property("text", Value::Text(Some("Rotate".into())))?;
    back.set_property("menu-name", Value::Text(Some("main".into())))?;
    back.set_property("inverted", Value::Bool(true))?;
    back.set_property("centered", Value::Bool(true))?;
    let page = pop.add(OwnedWidget::new(back.clone()))?;
    pop.set_page_submenu(page, Some("rotate"))?;
    view.set_popover(Some(&pop))?;
    prepare(&win, theme)?;
    pop.stack().widget().show_all()?;
    win.render_offscreen_surface(512, 388, ScaleFactor::default())?;
    // Each offscreen render unmaps the window, which dismisses its popover.
    for scale in [1, 2] {
        view.body().set_active(true)?;
        if let Some(e) = view.take_error() { return Err(e.into()); }
        buttons[3].widget().set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
        let frame = capture(&win, &format!("ModelButton-{mode}"), 512, 388, scale)?;
        let a = pop.widget().allocation();
        let bin = pop.stack().widget().allocation();
        let (x, y) = (a.x + bin.x, a.y + bin.y);
        for row in &buttons {
            let r = row.widget().allocation();
            check_ink(&frame, scale, x + 7, y + r.y + 5, 112, r.height - 10);
        }
        let radio = frame.pixel(((x + bin.width - 19) as u32)*scale, ((y + 16) as u32)*scale).unwrap();
        assert!(radio.red > 220 && radio.green > 220 && radio.blue > 220);
        let ring = frame.pixel(((x + bin.width - 12) as u32)*scale, ((y + 16) as u32)*scale).unwrap();
        assert!(ring.blue > ring.red.saturating_add(80));
    }
    for row in &buttons {
        assert!(row.widget().allocation().height >= 32);
        assert_eq!(row.label().widget().allocation().x, buttons[0].label().widget().allocation().x);
        assert!(!row.image().widget().is_visible());
    }
    view.body().set_active(true)?;
    assert!(view.body().is_active() && pop.widget().is_visible());
    buttons[2].button().clicked()?;
    assert!(pop.widget().is_visible());
    buttons[3].button().clicked()?;
    assert_eq!(pop.visible_submenu().as_deref(), Some("rotate"));
    back.button().clicked()?;
    assert_eq!(pop.visible_submenu().as_deref(), Some("main"));
    buttons[4].button().clicked()?;
    assert!(!view.body().is_active());
    win.widget().destroy();
    Ok(())
}

#[test]
fn classic_action_buttons() -> Result {
    for (mode, theme) in [("Light", Theme::light()), ("Dark", Theme::dark())] {
        set_theme(theme.clone());
        account_settings(mode, theme.clone())?;
        photo_viewer(mode, theme)?;
    }
    set_theme(Theme::light());
    Ok(())
}

#[test]
#[ignore = "requires a native display, run under xvfb-run"]
fn native_action_button_damage() -> Result {
    use hex_toolkit::{GdkNativeDisplayManager, application::ApplicationRuntime, toolkit_init::GtkInitialization};
    use std::{cell::RefCell, time::{Duration, Instant}};

    let runtime = ApplicationRuntime::with_display_manager(&GdkNativeDisplayManager::new());
    let init = GtkInitialization::new(&runtime);
    let mut argv = vec!["action-button-damage".into()];
    assert!(runtime.context().wait_future(init.init_check(&mut argv), Duration::from_secs(5))?);
    let win = Window::with_environment(&runtime.window_environment())?;
    win.set_accept_focus(false);
    win.set_default_size(800, 480);
    let root = WidgetBox::new(Vertical, 16);
    let bar = WidgetBox::new(Horizontal, 12);
    let permission = Permission::new(access(false), Rc::new(TestPermission));
    let lock = LockButton::new(&runtime.context(), Some(&permission))?;
    let view = MenuButton::new();
    view.set_caption("View")?;
    let menu = PopoverMenu::new()?;
    menu.set_transitions_enabled(false)?;
    let rows = WidgetBox::new(Vertical, 0);
    rows.widget().set_size_request(216, -1);
    let first = ModelButton::new()?;
    let second = ModelButton::new()?;
    for (row, text) in [(&first, "Show toolbar"), (&second, "Show status")] {
        row.set_property("text", Value::Text(Some(text.into())))?;
        row.set_property("role", Value::Role(Role::Check))?;
        rows.pack_start(OwnedWidget::new(row.clone()), false, true, 0)?;
    }
    menu.add(OwnedWidget::new(rows))?;
    view.set_popover(Some(&menu))?;
    bar.pack_start(OwnedWidget::new(lock.clone()), false, false, 0)?;
    bar.pack_end(OwnedWidget::new(view.clone()), false, false, 0)?;
    root.pack_start(OwnedWidget::new(bar), false, true, 0)?;
    let footer = Label::new("Unrelated footer");
    root.pack_end(OwnedWidget::new(footer.clone()), false, true, 0)?;
    win.set_child(Some(&OwnedWidget::new(root)))?;
    let seen = Rc::new(RefCell::new(Vec::new()));
    for (tag, widget) in [
        ("window", win.widget().clone()), ("lock", lock.widget()), ("menu", menu.widget()),
        ("first", first.widget()), ("second", second.widget()), ("footer", footer.widget().clone()),
    ] {
        let log = seen.clone();
        widget.connect_draw(move |draw| {
            log.borrow_mut().push((tag, draw.context.clip));
            false
        })?;
    }
    let sample = |name: &str, ms: u64| -> Result {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            runtime.main_loop().main_iteration_do(false)?;
            std::thread::sleep(Duration::from_millis(1));
        }
        let draws = seen.take();
        eprintln!("{name}: {draws:?}");
        if name != "initial" {
            assert!(!draws.iter().any(|(tag, _)| *tag == "footer"), "{name} repainted unrelated content");
            for (tag, clip) in &draws {
                if *tag == "window" {
                    assert!(clip.height() < 160, "{name} refreshed the window");
                }
            }
        }
        match name {
            "lock hover" | "unlock" | "lock" => {
                assert!(draws.iter().any(|(tag, _)| *tag == "lock"));
                assert!(draws.iter().all(|(_, r)| r.width() <= lock.widget().allocated_width() as u32));
            }
            "open" => assert!(draws.iter().any(|(tag, _)| *tag == "menu")),
            "row hover" | "check" => {
                assert!(!draws.is_empty());
                assert!(draws.iter().all(|(tag, _)| *tag == "first"));
            }
            "hover switch" => {
                for row in ["first", "second"] {
                    assert!(draws.iter().any(|(tag, _)| *tag == row));
                }
            }
            "idle" | "unchanged" => assert!(draws.is_empty()),
            _ => {}
        }
        if let Some(e) = win.widget().take_frame_error() { panic!("Frame error {e:?} class {:?}", win.widget().take_frame_class_error()); }
        if let Some(e) = win.widget().take_native_draw_error() { return Err(e.into()); }
        Ok(())
    };
    let screen = win.get_screen().unwrap().identity();
    let env = win.environment().style_environment();
    StyleEngine::new(Theme::light()).bind_screen(&env, &screen);
    bind(&OwnedWidget::new(win.clone()), &screen, &env)?;
    bind(&OwnedWidget::new(menu.clone()), &screen, &env)?;
    win.widget().show_all()?;
    menu.stack().widget().show_all()?;
    sample("initial", 450)?;
    assert!(lock.widget().get_mapped());
    eprintln!("lock allocation {:?}", lock.widget().allocation());
    lock.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
    sample("lock hover", 200)?;
    lock.widget().unset_state_flags(WidgetStateFlags::PRELIGHT)?;
    sample("leave lock", 150)?;
    lock.button().clicked()?;
    sample("unlock", 220)?;
    assert!(permission.state().allowed);
    lock.button().clicked()?;
    sample("lock", 220)?;
    assert!(!permission.state().allowed);
    view.body().set_active(true)?;
    sample("open", 300)?;
    if let Some(e) = view.take_error() { return Err(e.into()); }
    assert!(first.widget().get_mapped());
    eprintln!("menu {:?} first {:?}", menu.widget().allocation(), first.widget().allocation());
    first.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
    sample("row hover", 200)?;
    first.set_property("active", Value::Bool(true))?;
    sample("check", 200)?;
    first.set_property("active", Value::Bool(true))?;
    sample("unchanged", 120)?;
    first.widget().unset_state_flags(WidgetStateFlags::PRELIGHT)?;
    second.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
    sample("hover switch", 200)?;
    view.body().set_active(false)?;
    sample("close", 250)?;
    for _ in 0..2 {
        view.body().set_active(true)?;
        sample("open", 250)?;
        assert!(menu.widget().get_mapped());
        view.body().set_active(false)?;
        sample("close", 250)?;
        assert!(!menu.widget().get_mapped());
    }
    let hint = hex_toolkit::Popover::new(None)?;
    hint.set_transitions_enabled(false)?;
    let text = Label::new("Details");
    text.widget().show()?;
    hint.set_child(Some(&OwnedWidget::new(text)))?;
    view.set_popover(Some(&hint))?;
    view.body().set_active(true)?;
    sample("show hint", 250)?;
    assert!(hint.widget().get_mapped());
    view.body().set_active(false)?;
    sample("hide hint", 250)?;
    assert!(!hint.widget().get_mapped());
    if let Some(e) = view.take_error() { return Err(e.into()); }
    sample("idle", 350)?;
    win.widget().destroy();
    Ok(())
}
