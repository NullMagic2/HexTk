//! Timeline layout, URI selection, search and live image previews.
use hex_toolkit::{
    MainContext, MainLoop, OwnedWidget, RecentChooserDialog, RecentChooserWidget, RecentEnvironment, ResponseId,
    Window,
    color::RgbProfile,
    gdk_desktop::{GdkDisplay, GdkScreen},
    local_time::{CivilDate, unix_now},
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    theme::{StyleEngine, Theme, set_theme},
};
use std::{
    fs,
    time::{Duration, Instant},
};

#[test]
fn timeline_preserves_selection_and_updates_only_previews() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("hextk-timeline-{}", std::process::id()));
    fs::create_dir_all(dir.join("Pictures/Landscapes"))?;
    fs::write(dir.join("Pictures/Landscapes/Ocaso.png"), include_bytes!("../examples/assets/lake-trail.png"))?;
    let file = dir.join("recent.xbel");
    let mut xbel = String::from(
        r#"<xbel version="1.0" xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info" xmlns:b="http://www.freedesktop.org/standards/desktop-bookmarks">"#,
    );
    let now = unix_now();
    let zone = hex_toolkit::local_time::LocalTimeZone::local();
    let today = (now + i64::from(zone.offset_at(now))).div_euclid(86400);
    for (name, mime, days, h, m) in [
        ("Documents/Journal/Field notes.odt", "application/vnd.oasis.opendocument.text", 0, 14, 32),
        ("Pictures/Landscapes/Ocaso.png", "image/png", 0, 11, 8),
        ("Documents/Finance/Budget.ods", "application/vnd.oasis.opendocument.spreadsheet", 0, 9, 15),
        ("Home/Downloads/Trail map.pdf", "application/pdf", 1, 17, 46),
        ("Pictures/Studies/Sketch.png", "image/png", 1, 13, 15),
        ("Documents/Journal/Private.txt", "text/plain", 1, 8, 0),
    ] {
        let local = (today - days) * 86400 + h * 3600 + m * 60;
        let utc = local - i64::from(zone.offset_at(local));
        let date = CivilDate::from_days_since_epoch(utc.div_euclid(86400));
        let modified = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:00Z",
            date.year,
            date.month,
            date.day,
            utc.rem_euclid(86400) / 3600,
            utc.rem_euclid(3600) / 60
        );
        let private = if h == 8 { "<b:private/>" } else { "" };
        xbel.push_str(&format!(r#"<bookmark href="file://{}/{}" modified="{modified}"><info><metadata owner="http://freedesktop.org"><mime:mime-type type="{mime}"/>{private}</metadata></info></bookmark>"#,dir.display(),name.replace(' ',"%20")));
    }
    fs::write(&file, xbel + "</xbel>")?;
    let ctx = MainContext::new();
    let env = RecentEnvironment::new(MainLoop::new(ctx.clone()), None, Some(file))?;
    for (slug, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let view =
            ctx.wait_future(RecentChooserWidget::new(&env, Default::default()), Duration::from_secs(5))??;
        assert!(view.show_thumbnails());
        let rows = view.rows()?;
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].path.indices(), &[1]);
        assert_eq!(rows[3].path.indices(), &[5]);
        assert_eq!(rows[1].info.get_display_name(), "Ocaso.png");
        let win = Window::new();
        win.install_base_header_bar(Some("Recent files"), true)?;
        {
            let w = view.widget();
            w.set_margin_top(12);
            w.set_margin_bottom(12);
            w.set_margin_start(12);
            w.set_margin_end(12);
        }
        win.set_child(Some(&OwnedWidget::new(view.clone())))?;
        view.set_show_thumbnails(false);
        check_previews(&win, &view, &ctx, theme.clone(), slug, "", (430, 482))?;
        assert_eq!(view.chooser().get_current_uri(), Some(rows[1].uri.clone()));
        assert!(view.tree_view()?.get_selection().path_is_selected(&rows[1].path)?);
        let tree = view.tree_view()?;
        tree.get_selection().select_path(&hex_toolkit::TreePath::from_indices(&[0])?)?;
        assert_eq!(view.chooser().get_current_uri(), Some(rows[1].uri.clone()));
        view.search_entry().set_text("LANDscapes")?;
        assert_eq!(view.rows()?.len(), 1);
        assert_eq!(view.chooser().get_current_uri(), Some(rows[1].uri.clone()));
        view.search_entry().set_text("budget")?;
        assert_eq!(view.rows()?.len(), 1);
        assert_eq!(view.chooser().get_current_uri(), None);
        view.search_entry().set_text("not present")?;
        assert!(view.rows()?.is_empty());
        win.render_offscreen_surface(430, 482, ScaleFactor::default())?;
        view.search_entry().set_text("")?;
        assert_eq!(view.rows()?.len(), 5);
        let dialog = ctx.wait_future(
            RecentChooserDialog::new(None, None, &env, Default::default(), &[]),
            Duration::from_secs(5),
        )??;
        let window = dialog.window();
        let content = dialog.chooser_widget();
        assert!(dialog.show_thumbnails());
        dialog.set_show_thumbnails(false);
        assert!(!content.show_thumbnails());
        let open = dialog.dialog().get_widget_for_response(ResponseId::ACCEPT).unwrap().widget_state();
        let cancel = dialog.dialog().get_widget_for_response(ResponseId::CANCEL).unwrap().widget_state();
        assert!(!open.is_sensitive());
        assert_eq!(window.title().as_deref(), Some("Open recent file"));
        let size = window.default_size();
        check_previews(&window, &content, &ctx, theme, slug, "dialog-", (size.width as u32, size.height as u32))?;
        assert!(open.is_sensitive());
        let (a, b) = (open.allocation(), cancel.allocation());
        assert!(a.x + a.width < b.x && (a.x + b.x + b.width - size.width).abs() <= 1, "{a:?} {b:?}");
        assert!(dialog.toggle_thumbnails());
        assert!(content.show_thumbnails());
        assert!(!dialog.toggle_thumbnails());
        assert!(!content.show_thumbnails());
        dialog.set_show_thumbnails(true);
        assert!(dialog.show_thumbnails());
        assert_eq!(dialog.get_current_uri(), Some(rows[1].uri.clone()));
        assert!(open.is_sensitive());
        let responses = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = responses.clone();
        dialog.dialog().connect_response(move |(_, id)| seen.borrow_mut().push(*id));
        content.search_entry().set_text("no such file")?;
        assert!(!open.is_sensitive());
        assert!(dialog.selected_uris().is_empty());
        content.search_entry().activate()?;
        assert!(responses.borrow().is_empty());
        content.search_entry().set_text("budget")?;
        content.search_entry().activate()?;
        assert_eq!(dialog.get_current_uri(), Some(rows[2].uri.clone()));
        dialog
            .dialog()
            .get_widget_for_response(ResponseId::CANCEL)
            .unwrap()
            .downcast_ref::<hex_toolkit::widget::Button>()
            .unwrap()
            .clicked()?;
        assert_eq!(*responses.borrow(), [ResponseId::ACCEPT, ResponseId::CANCEL]);
        content.search_entry().set_text("")?;
        dialog.unselect_all()?;
        dialog.set_select_multiple(true)?;
        dialog.select_uri(&rows[0].uri)?;
        dialog.select_uri(&rows[1].uri)?;
        assert_eq!(dialog.selected_uris(), [rows[0].uri.clone(), rows[1].uri.clone()]);
    }
    let custom = ctx.wait_future(
        RecentChooserDialog::new(Some("Attach"), None, &env, Default::default(), &[("_Attach", ResponseId::OK)]),
        Duration::from_secs(5),
    )??;
    assert_eq!(custom.window().title().as_deref(), Some("Attach"));
    assert!(custom.dialog().get_widget_for_response(ResponseId::OK).is_some());
    assert!(custom.dialog().get_widget_for_response(ResponseId::ACCEPT).is_none());
    fs::remove_dir_all(dir)?;
    Ok(())
}

fn check_previews(
    win: &Window,
    view: &RecentChooserWidget,
    ctx: &MainContext,
    theme: Theme,
    slug: &str,
    prefix: &str,
    (width, height): (u32, u32),
) -> Result<(), Box<dyn std::error::Error>> {
    let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
    let styles = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&styles, &screen);
    let mut stack = vec![OwnedWidget::new(win.clone())];
    while let Some(obj) = stack.pop() {
        obj.widget_state().get_style_context()?.set_screen(Some(&screen), Some(&styles));
        stack.extend(obj.all_children()?);
    }
    win.widget().show_all()?;
    let render = || win.render_offscreen_surface(width, height, ScaleFactor::default());
    render()?;
    view.chooser().select_uri(&view.rows()?[1].uri)?;
    let icons = render()?;
    assert!(view.toggle_thumbnails());
    let start = Instant::now();
    let previews = loop {
        ctx.iteration()?;
        let frame = render()?;
        if frame.pixels() != icons.pixels() || start.elapsed() > Duration::from_secs(3) {
            break frame;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if let Ok(out) = std::env::var("HEXTK_CAPTURE_RECENT_DIR") {
        for (name, frame) in [("icons", &icons), ("timeline", &previews)] {
            let png = encode_png_rgba(
                frame.dimensions(),
                frame.pixels(),
                RgbProfile::Srgb,
                PngEncodeOptions::default(),
            )?;
            fs::write(format!("{out}/{prefix}{name}-{slug}.png"), png.bytes())?;
        }
    }
    let changed = icons.pixels().iter().zip(previews.pixels()).filter(|(a, b)| a != b).count();
    eprintln!("{slug}: {changed} pixels changed");
    assert!((100..=32 * 32).contains(&changed));
    check_damage(win, view, width, height)?;
    assert!(icons.pixels() == render()?.pixels());
    Ok(())
}

fn check_damage(
    win: &Window,
    view: &RecentChooserWidget,
    width: u32,
    height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::{
        GdkFrameClock,
        geometry::{GdkRectangle, PixelDimensions},
        surface::{CpuSurface, RgbaPixel},
        widget::WidgetDrawContext,
    };
    use std::{cell::RefCell, rc::Rc};
    let root = win.widget();
    let dims = PixelDimensions::new(width, height)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: width as i32, height: height as i32 })?;
    let clock = GdkFrameClock::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = log.clone();
    root.connect_draw(move |e| {
        seen.borrow_mut().push(e.context.clip);
        false
    })?;
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut stack = vec![OwnedWidget::new(win.clone())];
    while let Some(obj) = stack.pop() {
        let w = obj.widget_state();
        if w.is_visible() && w.is_child_visible() {
            w.set_mapped(true)?;
            stack.extend(obj.all_children()?);
        }
    }
    let epoch = clock.get_frame_time()? + 1_000_000;
    root.queue_draw()?;
    clock.drive_at(epoch)?;
    log.borrow_mut().clear();
    let start = Instant::now();
    for i in 1..=5 {
        clock.drive_at(epoch + i * 1_000_000)?;
    }
    let clips = log.take();
    eprintln!("Tide {:?} for {clips:?}", start.elapsed());
    assert!(!clips.is_empty());
    // The selection spans the file row with equal insets and no time column.
    assert!(clips.iter().all(|r| r.height() == 48
        && r.x() > 0
        && r.width() + 2 * r.x() as u32 == width
        && r.width() < view.search_entry().widget().allocation().width as u32));
    view.chooser().unselect_all()?;
    clock.drive_at(epoch + 6_000_000)?;
    clock.drive_at(epoch + 7_000_000)?;
    log.borrow_mut().clear();
    view.set_show_thumbnails(false);
    clock.drive_at(epoch + 8_000_000)?;
    let clips = log.take();
    eprintln!("thumbnail toggle: {clips:?}");
    assert_eq!(clips.len(), 1);
    assert_eq!((clips[0].width(), clips[0].height()), (32, 32));
    view.set_show_thumbnails(false);
    clock.drive_at(epoch + 9_000_000)?;
    assert!(log.borrow().is_empty());
    assert!(root.take_frame_class_error().is_none());
    assert!(root.take_frame_error().is_none());
    root.detach_frame_clock();
    view.chooser().select_uri(&view.rows()?[1].uri)?;
    Ok(())
}
