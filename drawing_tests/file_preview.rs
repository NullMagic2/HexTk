//! Exercise the composed preview, allocation and asynchronous chooser path.
use hex_toolkit::{
    FilePreview, Image, Label, OwnedWidget, TreeView, Window,
    color::RgbProfile,
    context::MainContext,
    file_chooser::{FileChooserAction, FileChooserWidget},
    file_filter::FilterMimeDatabase,
    gdk_desktop::{GdkDisplay, GdkScreen},
    geometry::PixelDimensions,
    image::ImagePixels,
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    surface::{CpuSurface, RgbaPixel},
    theme::{StyleEngine, Theme, set_theme},
    widget_object::WidgetObject,
};
use std::{
    fs,
    sync::Arc,
    time::{Duration, Instant},
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn bind(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result {
    obj.widget_state()
        .get_style_context()?
        .set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(&child, screen, env)?;
    }
    Ok(())
}
fn attach(win: &Window, theme: Theme) -> Result<StyleEngine> {
    set_theme(theme.clone());
    let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
    // Measure selection damage independently of the continuously animated Tide highlight.
    let settings = hex_toolkit::settings::SettingsRegistry::new().get_for_screen(&screen)?;
    settings.set_property("gtk-enable-animations", hex_toolkit::settings::SettingValue::Boolean(false))?;
    win.widget().set_settings(Some(settings))?;
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    engine.bind_screen(&env, &screen);
    bind(&OwnedWidget::new(win.clone()), &screen, &env)?;
    win.widget().show_all()?;
    Ok(engine)
}
const RED: RgbaPixel = RgbaPixel::new(234, 45, 78, 255);

#[test]
fn both_themes_center_image_and_caption_and_keep_separator_uniform() -> Result {
    let mut papers = Vec::new();
    for theme in [Theme::light(), Theme::dark()] {
        let win = Window::new();
        win.install_base_header_bar(Some("Open file"), true)?;
        let preview = FilePreview::new()?;
        let tree = TreeView::new()?;
        let pane = preview.split(&tree, OwnedWidget::new(tree.clone()), 200)?;
        win.set_child(Some(&OwnedWidget::new(pane.clone())))?;
        let source = Arc::new(ImagePixels::new(
            CpuSurface::new(PixelDimensions::new(640, 320)?, RED)?,
            RgbProfile::Srgb,
        ));
        preview.set_pixels(Some(source))?;
        let _engine = attach(&win, theme)?;
        let children = preview.show_all_children()?;
        assert_eq!(children.len(), 2);
        let image = children[0].downcast_ref::<Image>().unwrap();
        let caption = children[1].downcast_ref::<Label>().unwrap();
        assert_eq!(caption.text(), "640 × 320 px");
        for (position, scale) in [(200, 1), (325, 2)] {
            pane.set_position(position);
            let frame = win.render_offscreen_surface(660, 420, ScaleFactor::new(scale, 1)?)?;
            assert!(pane.take_class_error().is_none());
            let a = preview.widget().allocation();
            let im = image.widget().allocation();
            let label = caption.widget().allocation();
            let split_x = pane.widget().allocation().x + position;
            assert_eq!(pane.widget().allocation().x, 1);
            assert_eq!(a.x, split_x + 1);
            assert_eq!(a.x + a.width, 659);
            assert!((im.width - 2 * im.height).abs() <= 1);
            assert!((2 * (im.x - a.x) + im.width - a.width).abs() <= 1);
            assert!((im.y - a.y - (a.y + a.height - label.y - label.height)).abs() <= 1);
            assert!(im.y + im.height < label.y);
            let pixel = |x: i32, y: i32| frame.pixel(x as u32 * scale, y as u32 * scale).unwrap();
            let paper = pixel(a.x + 1, a.y + 2);
            if scale == 1 {
                papers.push(paper);
            }
            assert_eq!(pixel(im.x + im.width / 2, im.y + im.height / 2), RED);
            assert_eq!(pixel(im.x, im.y), paper);
            let line = pixel(split_x, a.y + 4);
            assert_ne!(line, paper);
            let rim = hex_toolkit::window_chrome::WindowChromeStyle::current().outer_rim;
            for y in a.y + 4..a.y + a.height - 24 {
                assert_eq!(pixel(0, y), rim);
                assert_eq!(pixel(659, y), rim);
                assert_eq!(pixel(split_x, y), line);
                assert_eq!(pixel(split_x + 1, y), paper);
            }
        }
        win.widget().destroy();
    }
    assert_ne!(papers[0], papers[1]);
    Ok(())
}

#[test]
fn chooser_loads_selected_file_and_discards_obsolete_previews() -> Result {
    let folder = std::env::temp_dir().join(format!(
        "hextk-file-preview-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    fs::create_dir(&folder)?;
    let file = folder.join("Photo.PNG");
    let text = folder.join("Notes.txt");
    let bytes = encode_png_rgba(
        PixelDimensions::new(100, 50)?,
        &vec![RED; 5000],
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )?;
    fs::write(&file, bytes.bytes())?;
    fs::write(&text, "test")?;
    let context = MainContext::new();
    let chooser = FileChooserWidget::new(
        FileChooserAction::Open,
        context.clone(),
        FilterMimeDatabase::new(),
    )?;
    let preview = chooser.file_preview();
    assert_eq!(preview.widget().style_class().get_type_name(), "HexFilePreview");
    assert_eq!(preview.widget().style_class().get_css_name(), "filepreview");
    assert!(!preview.widget().is_visible());
    chooser.set_filename(&file)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !preview.widget().is_visible() && Instant::now() < deadline {
        context.iteration()?;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(chooser.get_filename()?.as_ref(), Some(&file));
    assert_eq!(
        preview.pixels().unwrap().dimensions(),
        PixelDimensions::new(100, 50)?
    );
    let win = Window::new();
    win.install_base_header_bar(Some("Open file"), true)?;
    win.set_child(Some(&OwnedWidget::new(chooser.clone())))?;
    let _engine = attach(&win, Theme::light())?;
    let frame = win.render_offscreen_surface(1020, 640, ScaleFactor::new(1, 1)?)?;
    assert!(frame.pixels().iter().filter(|&&p| p == RED).count() > 4500);
    let visible_columns = || {
        chooser
            .tree_view()
            .get_columns()
            .iter()
            .filter(|col| col.get_visible())
            .count()
    };
    assert_eq!(visible_columns(), 1);
    chooser.set_filename(&file)?;
    chooser.set_filename(&text)?;
    for _ in 0..12 {
        context.iteration()?;
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(preview.pixels().is_none());
    assert!(!preview.widget().is_visible());
    assert!(visible_columns() > 1);
    chooser.set_action(FileChooserAction::Save)?;
    chooser.set_filename(&file)?;
    assert!(!preview.widget().is_visible());
    win.widget().destroy();
    fs::remove_file(file)?;
    fs::remove_file(text)?;
    fs::remove_dir(folder)?;
    Ok(())
}

#[test]
fn native_chooser_shows_hextk_dialog_for_all_actions() -> Result {
    use hex_toolkit::file_chooser::{FileChooserAction::*, FileChooserNative};
    for action in [Open, Save, SelectFolder, CreateFolder] {
        let native = FileChooserNative::new(
            Some("Choose"), None, action, None, None, MainContext::new(), FilterMimeDatabase::new(),
        )?;
        let window = native.fallback_dialog().window();
        native.show()?;
        assert!(window.widget().is_visible(), "{action:?}");
        native.hide()?;
        assert!(!window.widget().is_visible(), "{action:?}");
        native.destroy()?;
    }
    Ok(())
}

#[test]
fn file_dialog_views_share_selection_and_reflow() -> Result {
    check_file_views(false)
}

#[test]
fn embedded_file_views_share_selection_and_reflow() -> Result {
    check_file_views(true)
}

fn check_file_views(embedded: bool) -> Result {
    use hex_toolkit::{
        FileChooserDialog,
        FileChooserViewMode::{Details, LargeIcons, MediumIcons},
        dialog::ResponseId,
        file_chooser::FileChooserDesktopSettings,
    };
    let home = std::env::temp_dir().join(format!(
        "hextk-fileviews-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    fs::create_dir(&home)?;
    let folder = home.join("Documents/Projects");
    fs::create_dir_all(&folder)?;
    for name in [
        "Notes.txt",
        "Report.pdf",
        "Draft.odt",
        "Schedule.ods",
        "Sketch.svg",
        "Brief.pdf",
        "Project requirements.txt",
        "Budget.ods",
        "Travel.txt",
    ] {
        fs::write(folder.join(name), "Test")?;
    }
    let output = std::env::var_os("HEXTK_FILE_CAPTURES");
    for name in ["Ocaso", "Brisa", "Mango"] {
        let dest = folder.join(format!("{name}.png"));
        if output.is_some() {
            fs::copy(
                format!("apps/hexface/assets/verano/{}.png", name.to_lowercase()),
                dest,
            )?;
        } else {
            let png = encode_png_rgba(
                PixelDimensions::new(20, 10)?,
                &[RED; 200],
                RgbProfile::Srgb,
                PngEncodeOptions::default(),
            )?;
            fs::write(dest, png.bytes())?;
        }
    }
    let file = folder.join(if output.is_some() {
        "Brisa.png"
    } else {
        "Ocaso.png"
    });
    for (variant, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let ctx = MainContext::new();
        let mut desktop = FileChooserDesktopSettings::default();
        desktop.places.discovered = false;
        desktop.places.mounts.clear();
        desktop.places.volumes.clear();
        desktop.places.bookmarks.clear();
        desktop.places.home = Some(home.clone());
        let mime = FilterMimeDatabase::from_globs(
                "image/png:*.png\ntext/plain:*.txt\napplication/pdf:*.pdf\nimage/svg+xml:*.svg\napplication/vnd.oasis.opendocument.text:*.odt\napplication/vnd.oasis.opendocument.spreadsheet:*.ods",
                false,
            )?;
        let dialog;
        let (win, chooser) = if embedded {
            let widget = FileChooserWidget::with_desktop(FileChooserAction::Open, ctx.clone(), mime, desktop)?;
            let win = Window::new();
            win.install_base_header_bar(Some("File browser"), true)?;
            widget.widget().set_margins(hex_toolkit::WidgetMargins { left: 16, right: 16, top: 12, bottom: 16 });
            win.set_child(Some(&OwnedWidget::new(widget.clone())))?;
            (win, widget)
        } else {
            dialog = FileChooserDialog::with_desktop(
                Some("Open file"), None, FileChooserAction::Open, ctx.clone(), mime,
                &[("Open", ResponseId::ACCEPT), ("Cancel", ResponseId::CANCEL)], desktop,
            )?;
            (dialog.window(), dialog.chooser_widget())
        };
        let prefix = if embedded { "embedded-" } else { "" };
        let grid = chooser.icon_view();
        let _engine = attach(&win, theme)?;
        assert_eq!(chooser.view_mode(), Details);
        chooser.set_filename(&file)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while chooser.get_filename()?.is_none() && Instant::now() < deadline {
            ctx.iteration()?;
            std::thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(chooser.get_filename()?.as_ref(), Some(&file));
        let model = chooser.tree_view().get_model().unwrap();
        let mut columns = Vec::new();
        let scale = ScaleFactor::new(1, 1)?;
        for (label, mode) in [
            ("medium", MediumIcons),
            ("large", LargeIcons),
            ("details", Details),
        ] {
            let start = Instant::now();
            chooser.set_view_mode(mode)?;
            let switch = start.elapsed();
            assert_eq!(chooser.get_current_folder().as_ref(), Some(&folder));
            assert_eq!(chooser.get_filename()?.as_ref(), Some(&file));
            assert!(model.same_model(&chooser.tree_view().get_model().unwrap()));
            if mode == MediumIcons {
                win.render_offscreen_surface(1020, 640, scale)?;
                // The fixture has three images in the initial viewport.
                let until = Instant::now() + Duration::from_secs(15);
                let mut loaded = 0;
                while loaded < 3 && Instant::now() < until {
                    loaded += ctx.iteration()?.completed;
                    std::thread::sleep(Duration::from_millis(4));
                }
                assert!(loaded >= 3);
            }
            if mode == Details {
                let preview = chooser.file_preview();
                let until = Instant::now() + Duration::from_secs(10);
                while !preview.widget().is_visible() && Instant::now() < until {
                    ctx.iteration()?;
                    std::thread::sleep(Duration::from_millis(4));
                }
                assert!(preview.widget().is_visible());
            }
            let start = Instant::now();
            let frame = win.render_offscreen_surface(1020, 640, scale)?;
            eprintln!(
                "{variant} {label} switch {switch:?}, full offscreen render {:?}",
                start.elapsed()
            );
            if let Some(dir) = &output {
                for (suffix, image) in [
                    ("", frame.clone()),
                    (
                        "@2x",
                        win.render_offscreen_surface(1020, 640, ScaleFactor::new(2, 1)?)?,
                    ),
                ] {
                    let png = encode_png_rgba(
                        image.dimensions(),
                        image.pixels(),
                        RgbProfile::Srgb,
                        PngEncodeOptions::default(),
                    )?;
                    fs::write(
                        std::path::Path::new(dir).join(format!("{prefix}{label}-{variant}{suffix}.png")),
                        png.bytes(),
                    )?;
                }
            }
            if mode != Details {
                if mode == MediumIcons && output.is_none() && variant == "light" {
                    check_file_selection_damage(&win, &chooser)?;
                }
                assert!(model.same_model(&grid.get_model().unwrap()));
                assert_eq!(grid.get_selected_items()?.len(), 1);
                columns.push(
                    grid.allocation()?
                        .items
                        .iter()
                        .filter(|i| i.row == 0)
                        .count(),
                );
                if output.is_none() {
                    assert!(
                        frame.pixels().iter().filter(|p| **p == RED).count() > 1000,
                        "Missing thumbnails"
                    );
                }
            }
        }
        assert!(columns[0] > columns[1] && columns[1] > 1);
        use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GdkScrollDirection};
        let mut wheel = GdkEvent::new(GdkEventType::Scroll);
        let mut scroll = wheel.payload().clone();
        if let GdkEventPayload::Scroll { pointer, .. } = &mut scroll {
            pointer.state = hex_toolkit::accelerator::ACCEL_CONTROL;
        }
        wheel.set_payload(scroll.clone())?;
        chooser.tree_view().widget().emit_event(&wheel, true);
        assert_eq!(chooser.view_mode(), MediumIcons);
        if let GdkEventPayload::Scroll {
            direction, delta, ..
        } = &mut scroll
        {
            *direction = GdkScrollDirection::Smooth;
            delta.y = -1.0;
        }
        wheel.set_payload(scroll)?;
        grid.widget().emit_event(&wheel, true);
        assert_eq!(chooser.view_mode(), LargeIcons);
        win.render_offscreen_surface(760, 480, scale)?;
        assert!(
            grid.allocation()?
                .items
                .iter()
                .filter(|i| i.row == 0)
                .count()
                < columns[1]
        );
        let first = hex_toolkit::TreePath::from_indices(&[0])?;
        grid.click_item(&first, 1)?;
        assert_eq!(chooser.get_filename()?.unwrap(), folder.join("Brief.pdf"));
        chooser.set_select_multiple(true)?;
        grid.select_path(&hex_toolkit::TreePath::from_indices(&[1])?)?;
        let selected = chooser.get_filenames()?;
        assert_eq!(selected.len(), 2);
        chooser.set_view_mode(Details)?;
        assert_eq!(chooser.get_filenames()?, selected);
        chooser.set_view_mode(MediumIcons)?;
        assert_eq!(grid.get_selected_items()?.len(), 2);
        let start = Instant::now();
        for _ in 0..100 {
            chooser.set_view_mode(MediumIcons)?;
        }
        eprintln!("100 unchanged requests {:?}", start.elapsed());
        chooser.set_current_folder(&home)?;
        let until = Instant::now() + Duration::from_secs(10);
        while chooser.get_current_folder().as_ref() != Some(&home) && Instant::now() < until {
            ctx.iteration()?;
            std::thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(chooser.get_current_folder().as_ref(), Some(&home));
        assert_eq!(chooser.view_mode(), MediumIcons);
        assert!(grid.get_selected_items()?.is_empty());
        win.widget().destroy();
    }
    fs::remove_dir_all(home)?;
    Ok(())
}

// Exercise the real frame scheduler after the dialog has settled.
fn check_file_selection_damage(win: &Window, chooser: &FileChooserWidget) -> Result {
    let grid = chooser.icon_view();
    use hex_toolkit::{GdkFrameClock, TreePath, widget::WidgetDrawContext};
    use std::{cell::RefCell, rc::Rc};
    fn map_visible(obj: &OwnedWidget, mapped: bool) -> Result {
        let w = obj.widget_state();
        if w.is_visible() && w.is_child_visible() {
            w.set_mapped(mapped)?;
            for child in obj.all_children()? {
                map_visible(&child, mapped)?;
            }
        }
        Ok(())
    }
    let root = win.widget();
    let dims = PixelDimensions::new(1020, 640)?;
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clock = GdkFrameClock::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let clips = log.clone();
    map_visible(&OwnedWidget::new(win.clone()), true)?;
    root.connect_draw(move |draw| {
        clips.borrow_mut().push(draw.context.clip);
        false
    })?;
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels, dims.bounds())))?;
    let settle = || -> Result {
        for _ in 0..30 {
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
        panic!("chooser did not settle");
    };
    root.queue_draw()?;
    settle()?;
    assert!(!log.take().is_empty());
    chooser.set_view_mode(chooser.view_mode())?;
    settle()?;
    assert!(log.take().is_empty(), "unchanged view repainted");
    let first = TreePath::from_indices(&[0])?;
    let start = Instant::now();
    grid.select_path(&first)?;
    let change = start.elapsed();
    settle()?;
    let damage = log.take();
    eprintln!(
        "selection {change:?}, including frame {:?}, damage {damage:?}",
        start.elapsed()
    );
    assert_eq!(damage.len(), 2);
    assert!(damage.iter().all(|r| r.width() <= 200 && r.height() <= 110));
    grid.select_path(&first)?;
    settle()?;
    assert!(log.take().is_empty());
    grid.select_path(&TreePath::from_indices(&[6])?)?;
    settle()?;
    root.detach_frame_clock();
    map_visible(&OwnedWidget::new(win.clone()), false)?;
    Ok(())
}
