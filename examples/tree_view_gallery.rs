//! Native HexTk demonstration for Classic TreeView using the stock themed widget
//! without any custom preview CSS or manual column header classes.
//!
//! Capture headless PNGs:
//!   cargo run --example tree_view_gallery -- --capture-dir /tmp/hextk_tree

#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::column_store::{ColumnIter, ColumnTreeStore, ColumnType, ColumnValue};
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::svg::SvgDocument;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant, set_theme};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::{CellRendererPixbuf, CellRendererText, CellValue, TreePath, TreeViewColumn};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FOLDER_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#ce683b" d="M1 6Q1 3 4 3H9L12 6H21Q23 6 23 8V18Q23 21 20 21H4Q1 21 1 18Z"/><path fill="#fff1ce" d="M3 7H21V15H3Z"/><path fill="#ffac57" stroke="#d47839" d="M1.5 10Q1.5 8.5 3 8.5H21Q22.5 8.5 22.5 10V18Q22.5 20.5 20 20.5H4Q1.5 20.5 1.5 18Z"/><path stroke="#ffd691" d="M3 9.5H21"/></svg>"##;
const DOC_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 3Q4 1.5 6 1.5H14L20 7.5V21Q20 22.5 18 22.5H6Q4 22.5 4 21Z" fill="#eff6ff" stroke="#5884c0" stroke-width="1.4"/><path d="M14 2V8H20" fill="#b5d7ff" stroke="#5884c0"/><path d="M7 11H17M7 14H17M7 17H14" stroke="#4878bb" stroke-width="1.5"/></svg>"##;
const PHOTO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="1" y="3" width="22" height="18" rx="3" fill="#729feb"/><circle cx="17" cy="8" r="2.6" fill="#ffe5a2"/><path fill="#6854a5" d="M1 17L8 9L17 18L20 14L23 17V18Q23 21 20 21H4Q1 21 1 18Z"/><path fill="#d593d1" d="M1 17L8 9L13 14L8 12L5 16Z"/></svg>"##;

fn svg_pixels(svg: &str, size: u32) -> Result<Arc<ImagePixels>, Box<dyn std::error::Error>> {
    Ok(Arc::new(SvgDocument::parse(svg.as_bytes())?.render(size, size, None)?))
}

fn bind_subtree(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) {
    if let Ok(ctx) = obj.widget_state().get_style_context() {
        ctx.set_screen(Some(screen), Some(env));
    }
    if let Ok(children) = obj.all_children() {
        for child in children {
            bind_subtree(&child, screen, env);
        }
    }
}

fn build_stock_tree_window(theme: Theme) -> Result<(Window, TreeView, StyleEngine), Box<dyn std::error::Error>> {
    set_theme(theme.clone());
    let win = Window::new();
    win.set_title(Some("TreeView"))?;
    let bar = win.install_base_header_bar(Some("TreeView"), true)?;
    bar.synchronize_window_controls(
        HeaderBarDecorationContext {
            is_toplevel: true,
            sovereign: true,
            resizable: false,
            deletable: true,
            maximized: false,
            window_icon_available: false,
            application_menu_available: false,
            shell_shows_application_menu: false,
        },
        None,
    )?;

    let store = ColumnTreeStore::new(&[
        ColumnType::String,
        ColumnType::Boxed(std::any::TypeId::of::<Arc<ImagePixels>>()),
        ColumnType::String,
        ColumnType::I32,
    ])?;
    let folder = svg_pixels(FOLDER_SVG, 24)?;
    let doc = svg_pixels(DOC_SVG, 22)?;
    let photo = svg_pixels(PHOTO_SVG, 22)?;
    let add = |parent: Option<&ColumnIter>, name: &str, icon: &Arc<ImagePixels>, kind: &str| {
        store.insert_with_values(
            parent,
            -1,
            &[
                (0, ColumnValue::String(Some(name.into()))),
                (1, ColumnValue::boxed(icon.clone())),
                (2, ColumnValue::String(Some(kind.into()))),
                (3, ColumnValue::I32(if parent.is_none() { 600 } else { 400 })),
            ],
        )
    };
    let books = add(None, "Books", &folder, "Folder")?;
    add(Some(&books), "Reading list.txt", &doc, "Text document")?;
    let downloads = add(None, "Downloads", &folder, "Folder")?;
    add(Some(&downloads), "Release notes.txt", &doc, "Text document")?;
    let notes = add(None, "Notes", &folder, "Folder")?;
    add(Some(&notes), "Ideas.txt", &doc, "Text document")?;
    add(Some(&notes), "Meeting notes.txt", &doc, "Text document")?;
    let photos = add(None, "Pictures", &folder, "Folder")?;
    add(Some(&photos), "Mountains.jpg", &photo, "JPEG image")?;
    add(Some(&photos), "Sunset.png", &photo, "PNG image")?;

    let tree = TreeView::new_with_model(store.model())?;
    tree.set_enable_tree_lines(true)?;
    for (title, index) in [("Name", 0), ("Type", 2)] {
        let col = TreeViewColumn::new()?;
        col.set_title(title)?;
        col.set_expand(index == 0);
        col.set_min_width(if index == 0 { 280 } else { 190 })?;
        col.set_sort_column_id(index)?;
        if index == 0 {
            let icon = CellRendererPixbuf::new().renderer();
            icon.set_padding(7, 4)?;
            col.pack_start(&icon, false)?;
            col.add_attribute(&icon, "pixbuf", 1)?;
        }
        let label = CellRendererText::new().renderer();
        label.set_padding(if index == 0 { 4 } else { 14 }, 7)?;
        label.set_property("ellipsize", CellValue::I32(3))?;
        col.pack_start(&label, true)?;
        col.add_attribute(&label, "text", index as usize)?;
        if index == 0 {
            col.add_attribute(&label, "weight", 3)?;
        }
        tree.append_column(&col)?;
    }
    tree.expand_row(&store.get_path(&notes)?, false)?;
    tree.expand_row(&store.get_path(&photos)?, false)?;
    tree.set_cursor(&TreePath::from_indices(&[2, 1])?, None, false)?;

    let scroll = ScrolledWindow::new()?;
    scroll.set_shadow_type(FrameShadowType::In)?;
    scroll.set_child(Some(OwnedWidget::new(tree.clone())))?;

    let body = WidgetBox::new(BoxOrientation::Vertical, 0);
    body.widget().set_margin_top(22);
    body.widget().set_margin_bottom(22);
    body.widget().set_margin_start(22);
    body.widget().set_margin_end(22);
    body.pack_start(OwnedWidget::new(scroll), true, true, 0)?;
    win.set_child(Some(&OwnedWidget::new(body)))?;

    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    Ok((win, tree, engine))
}

fn save_png(path: &Path, surface: &CpuSurface) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )?;
    std::fs::write(path, png.bytes())?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut capture_dir: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--capture-dir" {
            capture_dir = args.next().map(PathBuf::from);
        }
    }
    let dir = capture_dir.unwrap_or_else(|| PathBuf::from("/tmp/hextk_tree_view_gallery"));
    for (slug, variant, scale) in [
        ("tree_view_light_100", ThemeVariant::Light, ScaleFactor::new(100, 100)?),
        ("tree_view_light_150", ThemeVariant::Light, ScaleFactor::new(150, 100)?),
        ("tree_view_light_200", ThemeVariant::Light, ScaleFactor::new(200, 100)?),
        ("tree_view_dark_200", ThemeVariant::Dark, ScaleFactor::new(200, 100)?),
    ] {
        let (win, _tree, _engine) = build_stock_tree_window(Theme::for_variant(variant))?;
        win.set_default_size(562, 494);
        win.widget().show_all()?;
        let surface = win.render_offscreen_surface(562, 494, scale)?;
        save_png(&dir.join(format!("{slug}.png")), &surface)?;
        win.widget().destroy();
    }
    println!("Captured stock TreeView galleries to {}", dir.display());
    Ok(())
}
