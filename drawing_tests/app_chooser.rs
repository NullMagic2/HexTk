//! Use an isolated application database. Never modify the desktop running the tests.
use hex_toolkit::{
    GdkFrameClock, OwnedWidget, ScrolledWindow, ScrolledWindowScrollContext,
    app_chooser::*,
    file_chooser::FileLocation,
    geometry::{GdkRectangle, PixelDimensions},
    surface::{CpuSurface, RgbaPixel},
    uri_launcher::DesktopDirectories,
    widget::{WidgetDrawContext, WidgetStateFlags},
};
use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
    rc::Rc,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Fixture(PathBuf, AppCatalog);
impl Fixture {
    fn new(name: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("hextk-chooser-{name}-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let apps = dir.join("applications");
        fs::create_dir(&apps)?;
        for i in 0..10 {
            let visibility = if i == 9 { "NoDisplay=true" } else { "" };
            fs::write(
                apps.join(format!("app{i}.desktop")),
                format!(
                    "[Desktop Entry]\nType=Application\nName=Editor {i}\nExec=/bin/true %f\nIcon=no-such-icon\n{visibility}\n"
                ),
            )?;
        }
        fs::write(dir.join("Notes.txt"), "Sample text")?;
        fs::write(
            dir.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=app1.desktop;\nimage/png=app8.desktop;\n[Added Associations]\ntext/plain=app0.desktop;app1.desktop;app2.desktop;app3.desktop;\n",
        )?;
        let catalog = AppCatalog::from_desktop_files(DesktopDirectories {
            config: vec![dir.clone()],
            data: vec![dir.clone()],
            desktops: vec![],
        });
        Ok(Self(dir, catalog))
    }
    fn dialog(&self) -> Result<AppChooserDialog> {
        let file = FileLocation::from_path(&self.0.join("Notes.txt"))?;
        Ok(AppChooserDialog::new_for_file(None, Default::default(), &file, &self.1)?)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn save_association_only_on_explicit_confirmation() -> Result {
    let fixture = Fixture::new("defaults")?;
    let path = fixture.0.join("mimeapps.list");
    let original = fs::read(&path)?;
    for (remember, accept) in [(true, false), (false, true), (true, true)] {
        let dialog = fixture.dialog()?;
        assert_eq!(dialog.get_app_info().unwrap().id, "app1.desktop");
        assert!(!dialog.default_button().is_active());
        assert!(dialog.default_button().label().contains(".txt"));
        let chooser = dialog.get_widget().unwrap();
        assert_eq!(chooser.rows().len(), 4);
        dialog.show_more_button().clicked()?;
        assert_eq!(chooser.rows().len(), 9);
        assert_eq!(chooser.get_app_info().unwrap().id, "app1.desktop");
        chooser.rows()[6].button.clicked()?;
        assert_eq!(chooser.get_app_info().unwrap().id, "app6.desktop");
        let accepted = Rc::new(Cell::new(None));
        let signal = accepted.clone();
        dialog.connect_response(move |r| signal.set(Some(r.accepted)));
        dialog.default_button().set_active(remember)?;
        assert_eq!(fs::read(&path)?, original);
        dialog.respond(accept)?;
        assert_eq!(accepted.get(), Some(accept));
        if !remember || !accept {
            assert_eq!(fs::read(&path)?, original);
        }
        dialog.window().widget().destroy();
    }
    let saved = fs::read_to_string(path)?;
    assert!(saved.contains("image/png=app8.desktop;"));
    assert!(saved.contains("[Default Applications]\ntext/plain=app6.desktop;"));
    assert_eq!(fixture.dialog()?.get_app_info().unwrap().id, "app6.desktop");
    Ok(())
}

fn scrolls(obj: &OwnedWidget, found: &mut Vec<ScrolledWindow>) -> Result {
    if let Some(s) = obj.downcast_ref::<ScrolledWindow>() {
        found.push(s.clone());
    }
    for child in obj.all_children()? {
        scrolls(&child, found)?;
    }
    Ok(())
}
fn settle_chooser(clock: &GdkFrameClock, root: &hex_toolkit::widget::WidgetState) -> Result {
    for _ in 0..12 {
        if !clock.drive_at(clock.get_frame_time()? + 20_000)? {
            return Ok(());
        }
        if let Some(e) = root.take_frame_class_error() {
            return Err(e.into());
        }
        if let Some(e) = root.take_frame_error() {
            return Err(e.into());
        }
    }
    panic!("chooser never settled");
}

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

#[test]
fn expanded_list_scrolls_independently_and_selection_is_local() -> Result {
    let fixture = Fixture::new("damage")?;
    let dialog = fixture.dialog()?;
    let chooser = dialog.get_widget().unwrap();
    let win = dialog.window();
    let root = win.widget();
    let engine = hex_toolkit::theme::StyleEngine::new(hex_toolkit::theme::Theme::light());
    let screen =
        hex_toolkit::gdk_desktop::GdkScreen::new(&hex_toolkit::gdk_desktop::GdkDisplay::new(":99")?, 0, ":99.0")?;
    // Isolate selection damage from the continuously moving Tide highlight.
    let settings = hex_toolkit::settings::SettingsRegistry::new().get_for_screen(&screen)?;
    settings.set_property("gtk-enable-animations", hex_toolkit::settings::SettingValue::Boolean(false))?;
    root.set_settings(Some(settings))?;
    let env = win.environment().style_environment();
    engine.bind_screen(&env, &screen);
    fn bind(
        obj: OwnedWidget,
        screen: &hex_toolkit::gdk_desktop::GdkScreen,
        env: &hex_toolkit::style_context::StyleEnvironment,
    ) -> Result {
        obj.widget_state().get_style_context()?.set_screen(Some(screen), Some(env));
        for child in obj.all_children()? {
            bind(child, screen, env)?;
        }
        Ok(())
    }
    bind(OwnedWidget::new(win.clone()), &screen, &env)?;
    root.show_all()?;
    let (_, compact) = root.get_preferred_size()?;
    let first = chooser.rows()[0].button.clone();
    dialog.show_more_button().clicked()?;
    let last = chooser.rows()[8].button.clone();
    dialog.show_more_button().clicked()?;
    assert_eq!(root.get_preferred_size()?.1, compact);
    assert_eq!(chooser.rows().len(), 4);
    chooser.set_show_other(true)?;
    last.clicked()?;
    assert!(chooser.rows()[8].button.widget().get_state_flags().contains(WidgetStateFlags::SELECTED));
    chooser.select_application("app1.desktop")?;
    bind(OwnedWidget::new(win.clone()), &screen, &env)?;
    let (_, full) = root.get_preferred_size()?;
    assert!(full.height > compact.height && full.width == compact.width);
    let dims = PixelDimensions::new(full.width as u32, full.height as u32)?;

    let tree = OwnedWidget::new(win.clone());
    let mut lists = Vec::new();
    scrolls(&tree, &mut lists)?;
    assert_eq!(lists.len(), 2);
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = log.clone();
    root.connect_draw(move |e| {
        seen.borrow_mut().push(e.context.clip);
        false
    })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let settle = || settle_chooser(&clock, &root);
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: full.width, height: full.height })?;
    map_visible(&tree)?;
    let field = dialog.search_entry().widget().allocation();
    assert!(field.width >= 400 && field.height >= 42, "{field:?}");
    root.queue_draw()?;
    settle()?;
    log.take();
    chooser.select_application("app2.desktop")?;
    settle()?;
    let changed = log.take();
    assert!(!changed.is_empty() && changed.iter().all(|clip| clip.height() <= 88), "{changed:?}");
    first.clicked()?;
    settle()?;
    let changed = log.take();

    assert!(first.widget().get_state_flags().contains(WidgetStateFlags::SELECTED));
    assert_eq!(changed.len(), 2);
    assert!(changed.iter().all(|clip| clip.height() == 44));
    first.clicked()?;
    settle()?;
    assert!(log.take().is_empty());
    // Compare the chooser content after a partial draw with a fresh draw.
    // Restrict this comparison to the interior, excluding window edge antialiasing.
    let content = || {
        let width = full.width as usize;
        let a = chooser.widget().allocation();
        pixels
            .borrow()
            .pixels()
            .chunks_exact(width)
            .skip(a.y as usize)
            .take(a.height as usize)
            .flat_map(|r| r[a.x as usize..(a.x + a.width) as usize].iter().copied())
            .collect::<Vec<_>>()
    };
    let saved = content();
    root.queue_draw()?;
    settle()?;
    assert!(saved == content(), "selection left stale pixels");
    log.take();
    let footer = dialog.default_button().widget().allocation();
    ScrolledWindowScrollContext::new(&lists[1])?
        .scroll_to(hex_toolkit::widget_layout::WidgetLayoutAxis::Vertical, 44.)?;
    settle()?;
    let scrolled = log.take();

    let after_scroll = content();
    // Exclude the scrollbar itself. The second row should now occupy the first slot.
    let bounds = chooser.widget().allocation();
    let view = scrolled.iter().max_by_key(|clip| clip.width()).unwrap();
    let row = |i: usize| {
        let y = (view.y() - i64::from(bounds.y)) as usize + 22 + i * 44;
        let x = (view.x() - i64::from(bounds.x)) as usize;
        let start = y * bounds.width as usize + x;
        start..start + view.width() as usize
    };
    assert!(after_scroll[row(0)] != saved[row(0)], "scroll must move the rendered rows");
    assert!(after_scroll[row(0)] == saved[row(1)], "rows did not move by one slot");
    root.queue_draw()?;
    settle()?;
    log.take();
    assert!(after_scroll == content(), "scroll left stale pixels");
    assert!(lists[1].vadjustment().get_value() > 0.);
    assert_eq!(lists[0].vadjustment().get_value(), 0.);
    assert_eq!(dialog.default_button().widget().allocation(), footer);
    assert!(!scrolled.is_empty() && scrolled.iter().all(|clip| clip.height() <= 176));
    settle()?;
    assert!(log.take().is_empty());
    for key in ["editor 7", "no matches", ""] {
        dialog.search_entry().set_text(key)?;
        settle()?;
        assert!(!log.take().contains(&dims.bounds()));
    }
    for expanded in [false, true] {
        dialog.show_more_button().clicked()?;
        assert_eq!(chooser.get_show_other(), expanded);
        settle()?;
        assert!(!log.take().contains(&dims.bounds()));
    }
    settle()?;
    assert!(log.take().is_empty());
    root.destroy();
    Ok(())
}

#[test]
fn search_all_and_restore_selection() -> Result {
    let fixture = Fixture::new("search")?;
    let dialog = fixture.dialog()?;
    let chooser = dialog.get_widget().unwrap();
    let entry = dialog.search_entry();
    assert!(entry.widget().is_visible());
    let win = dialog.window();
    win.widget().show_all()?;
    let size = win.widget().get_preferred_size()?.1;
    entry.set_text("EDITOR 7")?;
    assert!(dialog.take_error().is_none());
    assert_eq!(chooser.rows().len(), 1);
    assert_eq!(chooser.get_app_info().unwrap().id, "app7.desktop");
    assert_eq!(size, win.widget().get_preferred_size()?.1);
    entry.set_text("no match")?;
    assert!(chooser.rows().is_empty());
    assert!(dialog.respond(true).is_err());
    entry.set_text("")?;
    assert_eq!(chooser.rows().len(), 4);
    assert_eq!(chooser.get_app_info().unwrap().id, "app1.desktop");
    chooser.set_show_other(true)?;
    chooser.select_application("app5.desktop")?;
    entry.set_text("Editor 1")?;
    assert_eq!(chooser.rows().len(), 1);
    entry.set_text("")?;
    assert!(chooser.get_show_other());
    assert_eq!(chooser.rows().len(), 9);
    assert_eq!(chooser.get_app_info().unwrap().id, "app5.desktop");
    win.widget().destroy();
    Ok(())
}

#[test]
fn button_popup_preserves_layout_and_commits_only_accepted_choices() -> Result {
    let fixture = Fixture::new("button")?;
    let path = fixture.0.join("mimeapps.list");
    let original = fs::read(&path)?;
    let chooser = AppChooserButton::new(Some("text/plain"), &fixture.1)?;
    OwnedWidget::new(chooser.clone()).show_all()?;
    let menu = chooser.popup().unwrap();
    let shell = menu.shell();
    let items = shell.items();
    assert_eq!(items.len(), 6);
    assert!(items[4].is_separator_item());
    assert_eq!(items[5].get_label()?.as_deref(), Some("Other application…"));
    assert!(!menu.widget().is_visible());
    assert_eq!(chooser.get_app_info().unwrap().id, "app1.desktop");
    let changes = Rc::new(Cell::new(0));
    let count = changes.clone();
    chooser.connect_changed(move |name| {
        if *name == "application" {
            count.set(count.get() + 1);
        }
    });
    let size = chooser.widget().get_preferred_size()?;
    chooser.button().clicked()?;
    assert!(chooser.take_error().is_none());
    assert!(menu.widget().is_visible());
    assert_eq!(shell.get_selected_item().unwrap().get_label()?, items[1].get_label()?);
    assert_eq!(chooser.widget().get_preferred_size()?, size);
    shell.activate_item(&items[2], true)?;
    assert_eq!(chooser.get_app_info().unwrap().id, "app2.desktop");
    assert!(!menu.widget().is_visible());
    items[2].activate()?;
    assert_eq!(changes.get(), 1);
    assert_eq!(original, fs::read(&path)?);
    chooser.button().clicked()?;
    shell.activate_item(&items[5], true)?;
    let dialog = chooser.open_dialog()?;
    assert_eq!(dialog.get_app_info().unwrap().id, "app2.desktop");
    dialog.search_entry().set_text("Editor 6")?;
    assert_eq!(dialog.get_app_info().unwrap().id, "app6.desktop");
    dialog.respond(false)?;
    assert_eq!(chooser.get_app_info().unwrap().id, "app2.desktop");
    assert_eq!(original, fs::read(&path)?);
    let dialog = chooser.open_dialog()?;
    dialog.search_entry().set_text("Editor 6")?;
    dialog.respond(true)?;
    assert_eq!(chooser.get_app_info().unwrap().id, "app6.desktop");
    assert_eq!(changes.get(), 2);
    assert_eq!(original, fs::read(&path)?);
    chooser.button().clicked()?;
    let expanded = chooser.popup().unwrap();
    assert_eq!(
        expanded.shell().get_selected_item().unwrap().get_label()?.as_deref(),
        Some("Editor 6")
    );
    expanded.popdown()?;
    assert!(chooser.take_error().is_none());
    chooser.refresh()?;
    assert_eq!(chooser.get_app_info().unwrap().id, "app6.desktop");
    chooser.widget().destroy();
    Ok(())
}

#[test]
fn button_handles_custom_items_and_empty_catalog() -> Result {
    let fixture = Fixture::new("button-empty")?;
    let chooser = AppChooserButton::new(Some("application/x-unassociated"), &fixture.1)?;
    assert!(chooser.get_app_info().is_none());
    assert_eq!(chooser.popup().unwrap().shell().items().len(), 1);
    chooser.set_show_dialog_item(false)?;
    assert!(!chooser.button().widget().is_sensitive());
    chooser.append_separator()?;
    chooser.append_custom_item("ask", "Always ask", None)?;
    assert!(chooser.append_custom_item("ask", "Duplicate", None).is_err());
    let hits = Rc::new(Cell::new(0));
    let count = hits.clone();
    chooser.connect_custom_item_activated(Some("ask"), move |_| count.set(count.get() + 1));
    let entries = chooser.popup().unwrap().shell().items();
    assert_eq!(entries.len(), 1);
    entries[0].activate()?;
    chooser.set_active_custom_item("ask")?;
    chooser.refresh()?;
    assert!(chooser.get_app_info().is_none());
    assert_eq!(hits.get(), 1);
    Ok(())
}

#[test]
fn button_updates_stay_local() -> Result {
    use hex_toolkit::{Label, WidgetBox, box_layout::BoxOrientation};
    let fixture = Fixture::new("button-draw")?;
    let chooser = AppChooserButton::new(Some("text/plain"), &fixture.1)?;
    let host = WidgetBox::new(BoxOrientation::Vertical, 12);
    host.pack_start(OwnedWidget::new(chooser.clone()), false, true, 0)?;
    host.pack_start(OwnedWidget::new(Label::new("Unrelated content")), true, true, 0)?;
    let tree = OwnedWidget::new(host.clone());
    tree.show_all()?;
    let root = host.widget();
    let dims = PixelDimensions::new(320, 200)?;
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = log.clone();
    root.connect_draw(move |e| {
        seen.borrow_mut().push(e.context.clip);
        false
    })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels, dims.bounds())))?;
    let settle = || settle_chooser(&clock, &root);
    root.size_allocate(GdkRectangle {
        x: 0,
        y: 0,
        width: 320,
        height: 200,
    })?;
    map_visible(&tree)?;
    root.queue_draw()?;
    settle()?;
    log.take();
    let bounds = chooser.widget().allocation();
    let check = || -> Result {
        settle()?;
        let clips = log.take();
        // A checked transition may span several frames, all confined to the button.
        assert!(
            !clips.is_empty()
                && clips.iter().all(|c| c.y() >= i64::from(bounds.y)
                    && c.y() + i64::from(c.height()) <= i64::from(bounds.y + bounds.height)),
            "{clips:?}"
        );
        Ok(())
    };
    let menu = chooser.popup().unwrap();
    let items = menu.shell().items();
    chooser.button().clicked()?;
    check()?;
    menu.shell().activate_item(&items[0], true)?;
    check()?;
    for _ in 0..100 {
        items[0].activate()?;
    }
    assert_eq!(chooser.popup().unwrap().id(), menu.id());
    settle()?;
    assert!(log.take().is_empty());
    root.destroy();
    Ok(())
}

#[test]
#[ignore = "requires a native display, run under xvfb-run"]
fn button_native_popup() -> Result {
    use hex_toolkit::{application::ApplicationRuntime, toolkit_init::GtkInitialization, window::Window};
    use std::time::{Duration, Instant};
    let fixture = Fixture::new("button-native")?;
    let runtime = ApplicationRuntime::with_display_manager(&hex_toolkit::GdkNativeDisplayManager::new());
    let timeout = Duration::from_secs(5);
    let init = GtkInitialization::new(&runtime);
    assert!(
        runtime
            .context()
            .wait_future(init.init_check(&mut vec!["chooser".into()]), timeout)?
    );
    let win = Window::with_environment(&runtime.window_environment())?;
    win.set_accept_focus(false);
    win.set_default_size(290, 40);
    let btn = AppChooserButton::new(Some("text/plain"), &fixture.1)?;
    win.set_child(Some(&OwnedWidget::new(btn.clone())))?;
    win.widget().show_all()?;
    let menu = btn.popup().unwrap();
    let wait = |what: &str, condition: &dyn Fn() -> bool| -> Result {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < timeout,
                "timed out waiting for {what}, visible {}, mapped {}, error {:?}",
                menu.widget().is_visible(),
                menu.widget().get_mapped(),
                menu.shell().take_class_error()
            );
            runtime.main_loop().main_iteration_do(false)?;
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    };
    wait("button", &|| btn.widget().get_mapped())?;
    let items = menu.shell().items();
    let painted = Rc::new(Cell::new(false));
    let seen = painted.clone();
    menu.widget().connect_draw(move |_| {
        seen.set(true);
        false
    })?;
    for _ in 0..3 {
        painted.set(false);
        btn.button().clicked()?;
        assert_eq!(btn.take_error().map(|e| e.to_string()), None);
        wait("popup", &|| menu.widget().get_mapped())?;
        wait("first paint", &|| painted.get())?;
        // Check after the content has measured and painted, not just initial placement.
        let until = Instant::now() + Duration::from_millis(150);
        wait("layout", &|| Instant::now() >= until)?;
        assert_eq!(menu.widget().allocation().width, btn.widget().allocation().width);
        assert_eq!(
            menu.shell().get_selected_item().unwrap().get_label()?,
            items[1].get_label()?
        );
        menu.shell().select_item(&items[3])?;
        menu.popdown()?;
        wait("dismissal", &|| !menu.widget().get_mapped())?;
    }
    win.widget().destroy();
    Ok(())
}
