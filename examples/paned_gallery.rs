//! Module: hex_toolkit.examples.paned_gallery
//! Purpose: Exercise the native resizable Paned in an open-file preview.
//! Architecture: Stock Classic widgets and a small sample model. Open reports a
//! selection to stdout without launching anything. Set HEXTK_PREVIEW_PNG to
//! supply a different sample when running outside the Hexface workspace.
//! --capture-dir DIR writes native RGBA renders with transparent corners at 1× and 2×.
#![deny(unsafe_code)]

use hex_toolkit::{
    Button, CellRendererPixbuf, CellRendererText, CellValue, FilePreview, GdkNativeDisplayManager,
    OwnedWidget, TreePath, TreeView, TreeViewColumn, Window,
    application::ApplicationRuntime,
    box_layout::BoxOrientation::{Horizontal, Vertical},
    column_store::{ColumnIter, ColumnListStore, ColumnSortColumn, ColumnType, ColumnValue},
    image::{ImagePixels, load_image_file_pixels},
    png::PngDecodeOptions,
    theme::{StyleEngine, Theme, set_theme},
    toolkit_init::GtkInitialization,
    tree_model_sort::TreeSortOrder,
    widget::WidgetChange,
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
};
use std::{path::PathBuf, sync::Arc, time::Duration};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PICTURE: usize = 1;
const FILES: [(&str, &str); 5] = [
    ("Notes.txt", "text-x-generic"),
    ("Ocaso.png", "image-x-generic"),
    ("Report.pdf", "application-pdf"),
    ("Schedule.ods", "x-office-spreadsheet"),
    ("Sketch.svg", "image-svg+xml"),
];

fn file_list() -> Result<TreeView> {
    let store = ColumnListStore::new(&[
        ColumnType::String,
        ColumnType::Boxed(std::any::TypeId::of::<Arc<ImagePixels>>()),
    ])?;
    for (name, mime) in FILES {
        let path =
            PathBuf::from("/usr/share/icons/Yaru/24x24/mimetypes").join(format!("{mime}.png"));
        let mut values = vec![(0, ColumnValue::String(Some(name.into())))];
        if let Ok(pixels) = load_image_file_pixels(&path, PngDecodeOptions::pixbuf()) {
            values.push((1, ColumnValue::boxed(pixels)));
        }
        store.insert_with_values(-1, &values)?;
    }
    store
        .model()
        .set_sort_column_id(ColumnSortColumn::Column(0), TreeSortOrder::Ascending)?;
    let tree = TreeView::new_with_model(store.model())?;
    tree.set_show_expanders(false)?;
    let column = TreeViewColumn::new()?;
    column.set_title("Name")?;
    column.set_expand(true);
    column.set_sort_column_id(0)?;
    let icon = CellRendererPixbuf::new().renderer();
    icon.set_padding(16, 11)?;
    column.pack_start(&icon, false)?;
    column.add_attribute(&icon, "pixbuf", 1)?;
    let text = CellRendererText::new().renderer();
    text.set_padding(0, 10)?;
    text.set_property("ellipsize", CellValue::I32(3))?;
    column.pack_start(&text, true)?;
    column.add_attribute(&text, "text", 0)?;
    tree.append_column(&column)?;
    Ok(tree)
}

fn selected(tree: &TreeView) -> Option<String> {
    let path = tree.get_cursor().ok()?.0?;
    let model = tree.get_model()?;
    let mut iter = ColumnIter::invalid();
    if !model.get_iter(&mut iter, &path).ok()? {
        return None;
    }
    match model.get_value(&iter, 0).ok()? {
        ColumnValue::String(s) => s,
        _ => None,
    }
}

fn sample() -> Result<Arc<ImagePixels>> {
    let file = std::env::var_os("HEXTK_PREVIEW_PNG")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            let asset = "Hexface/apps/hexface/assets/verano/ocaso.png";
            let sibling = dir.join("..").join(asset);
            if sibling.is_file() {
                sibling
            } else {
                dir.join("work").join(asset)
            }
        });
    Ok(load_image_file_pixels(&file, PngDecodeOptions::pixbuf())?)
}

fn populate(win: &Window) -> Result<hex_toolkit::Paned> {
    win.set_title(Some("Open file"))?;
    win.install_base_header_bar(Some("Open file"), true)?;
    win.set_default_size(760, 464);
    let root = WidgetBox::new(Vertical, 12);
    let tree = file_list()?;
    let preview = FilePreview::new()?;
    let pane = preview.split(&tree, OwnedWidget::new(tree.clone()), 284)?;
    let pixels = sample()?;
    preview.set_pixels(Some(pixels.clone()))?;
    tree.connect_cursor_changed(move |tree| {
        let show = selected(tree).as_deref() == Some(FILES[PICTURE].0);
        if let Err(e) = preview.set_pixels(show.then(|| pixels.clone())) {
            eprintln!("Could not update preview: {e}");
        }
    });
    tree.set_cursor(&TreePath::from_indices(&[PICTURE as i32])?, None, false)?;
    root.pack_start(OwnedWidget::new(pane.clone()), true, true, 0)?;

    let actions = WidgetBox::new(Horizontal, 12);
    actions.widget().set_margin_bottom(14);
    actions.widget().set_margin_end(18);
    actions
        .widget()
        .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
    let open = Button::new("Open");
    let cancel = Button::new("Cancel");
    for button in [&open, &cancel] {
        button.widget().set_size_request(104, 36);
        actions.pack_start(OwnedWidget::new(button.clone()), false, true, 0)?;
    }
    let weak = win.widget().downgrade();
    open.connect_clicked(move |_| {
        if let Some(name) = selected(&tree) {
            println!("{name}");
            if let Some(widget) = weak.upgrade() {
                widget.destroy();
            }
        }
    })?;
    let weak = win.widget().downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(widget) = weak.upgrade() {
            widget.destroy();
        }
    })?;
    root.pack_start(OwnedWidget::new(actions), false, true, 0)?;
    win.set_child(Some(&OwnedWidget::new(root)))?;
    Ok(pane)
}

// Export before the display server flattens the window onto an opaque background.
fn capture(dir: PathBuf) -> Result<()> {
    use hex_toolkit::{
        color::RgbProfile,
        gdk_desktop::{GdkDisplay, GdkScreen},
        png::{PngEncodeOptions, encode_png_rgba},
        scaling::ScaleFactor,
        style_context::StyleEnvironment,
    };
    fn bind(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result<()> {
        obj.widget_state()
            .get_style_context()?
            .set_screen(Some(screen), Some(env));
        for child in obj.all_children()? {
            bind(&child, screen, env)?;
        }
        Ok(())
    }
    std::fs::create_dir_all(&dir)?;
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let win = Window::new();
        let pane = populate(&win)?;
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        engine.bind_screen(&env, &screen);
        bind(&OwnedWidget::new(win.clone()), &screen, &env)?;
        let save = |stem: &str, w, h, scale| -> Result<()> {
            let frame = win.render_offscreen_surface(w, h, ScaleFactor::new(scale, 1)?)?;
            let png = encode_png_rgba(
                frame.dimensions(),
                frame.pixels(),
                RgbProfile::Srgb,
                PngEncodeOptions::default(),
            )?;
            std::fs::write(dir.join(format!("{stem}.png")), png.bytes())?;
            Ok(())
        };
        save(name, 760, 464, 1)?;
        save(&format!("{name}@2x"), 760, 464, 2)?;
        if name == "light" {
            pane.set_position(370);
            save("wide", 930, 540, 1)?;
        }
        win.widget().destroy();
    }
    Ok(())
}

fn main() -> Result<()> {
    if let Some(dir) = std::env::args_os()
        .skip_while(|s| s != "--capture-dir")
        .nth(1)
    {
        return capture(dir.into());
    }
    let manager = GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let mut argv = std::env::args().take(1).collect();
    if !runtime
        .context()
        .wait_future(init.init_check(&mut argv), Duration::from_secs(10))?
    {
        return Err("No display available".into());
    }
    let display = manager.get_default_display().ok_or("Missing display")?;
    let screen = display.get_default_screen().identity();
    let theme = if std::env::args().any(|arg| arg == "--dark") {
        Theme::dark()
    } else {
        Theme::light()
    };
    set_theme(theme.clone());
    let engine = StyleEngine::new(theme);
    engine.bind_screen(&init.style_environment(), &screen);
    let win = Window::with_environment(&runtime.window_environment())?;
    populate(&win)?;
    let quit = runtime.main_loop();
    win.widget().connect_changed(move |change| {
        if matches!(change, WidgetChange::Destroyed) {
            quit.main_quit();
        }
    })?;
    win.widget().show_all()?;
    if let Some(error) = win.take_native_error() {
        return Err(error.into());
    }
    runtime.main_loop().main()?;
    Ok(())
}
