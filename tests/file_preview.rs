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

fn find_preview(widget: &OwnedWidget) -> Option<FilePreview> {
    if let Some(preview) = widget.downcast_ref::<FilePreview>() {
        return Some(preview.clone());
    }
    widget.all_children().ok()?.iter().find_map(find_preview)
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
    let preview = find_preview(&OwnedWidget::new(chooser.clone())).unwrap();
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
