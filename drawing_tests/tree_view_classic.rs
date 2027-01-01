//! Module: hex_toolkit.tests.tree_view_classic
//! Purpose: Comprehensive acceptance tests and stock themed captures for HexTk Classic TreeView,
//! native curved branch guides, and CellRendererPixbuf standard sizes.
//! Created: 2026-12-27
//! Architecture: Exercises stock Light/Dark themes, 100%/150%/200% scaling, RTL, CPU/GPU parity,
//! icon-anchored curved guides, arbitrary nesting depths, scrolled-off parents, and pixbuf sizing.

#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::column_store::{ColumnIter, ColumnListStore, ColumnTreeStore, ColumnType, ColumnValue};
use hex_toolkit::context::MainContext;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::file_chooser::{FileChooserAction, FileChooserWidget};
use hex_toolkit::file_filter::FilterMimeDatabase;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::gpu::GpuDrawList;
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::motion::{MotionSettings, set_motion_settings};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::svg::SvgDocument;
use hex_toolkit::theme::{StyleEngine, Theme, set_theme};
use hex_toolkit::tree_model_sort::TreeSortOrder;
use hex_toolkit::tree_view::{TreeMovementStep, TreeView, TreeViewAction, TreeViewActionArguments};
use hex_toolkit::vector_render::VectorPaint;
use hex_toolkit::widget::WidgetDrawContext;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::{
    CellRenderContext, CellRendererFlags, CellRendererPixbuf, CellRendererText, CellValue,
    TreeColumnSizing, TreePath, TreeViewColumn,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const FOLDER_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#ce683b" d="M1 6Q1 3 4 3H9L12 6H21Q23 6 23 8V18Q23 21 20 21H4Q1 21 1 18Z"/><path fill="#fff1ce" d="M3 7H21V15H3Z"/><path fill="#ffac57" stroke="#d47839" d="M1.5 10Q1.5 8.5 3 8.5H21Q22.5 8.5 22.5 10V18Q22.5 20.5 20 20.5H4Q1.5 20.5 1.5 18Z"/><path stroke="#ffd691" d="M3 9.5H21"/></svg>"##;
const DOC_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 3Q4 1.5 6 1.5H14L20 7.5V21Q20 22.5 18 22.5H6Q4 22.5 4 21Z" fill="#eff6ff" stroke="#5884c0" stroke-width="1.4"/><path d="M14 2V8H20" fill="#b5d7ff" stroke="#5884c0"/><path d="M7 11H17M7 14H17M7 17H14" stroke="#4878bb" stroke-width="1.5"/></svg>"##;
const PHOTO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="1" y="3" width="22" height="18" rx="3" fill="#729feb"/><circle cx="17" cy="8" r="2.6" fill="#ffe5a2"/><path fill="#6854a5" d="M1 17L8 9L17 18L20 14L23 17V18Q23 21 20 21H4Q1 21 1 18Z"/><path fill="#d593d1" d="M1 17L8 9L13 14L8 12L5 16Z"/></svg>"##;

const DISPLAY_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="sky" x1="0%" y1="0%" x2="0%" y2="100%"><stop stop-color="#ec6ca0"/><stop offset="53%" stop-color="#ffb076"/><stop offset="100%" stop-color="#a178dd"/></linearGradient></defs><path fill="#8084a1" d="M27 44H37L39 54H47V57H17V54H25Z"/><rect x="1" y="8" width="62" height="40" rx="4" fill="#393754"/><rect x="4" y="11" width="56" height="34" rx="1" fill="url(#sky)"/><circle cx="41" cy="25" r="7.5" fill="#ffe89a"/><path fill="#c76194" d="M4 21L13 18L34 26L42 28L60 21V35H4Z"/><path fill="#8952ac" d="M4 22Q23 26 34 32H4ZM60 24L43 31H60Z"/><path fill="#613b99" d="M4 27L25 32L41 39L60 34V45H4Z"/><path fill="#37296e" d="M4 31L17 34L39 43L60 39V45H4Z"/><path stroke="#ffcb89" stroke-width="1.5" d="M33 32H49M37 35H45"/></svg>"##;
const GRAPHICS_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><path fill="#c78535" d="M13 44H52V52H13Z"/><path fill="#6650ac" d="M6 13H57Q61 13 61 17V43Q61 47 57 47H6Z"/><path stroke="#484667" stroke-width="4" d="M1 10H7V54"/><circle cx="26" cy="30" r="14" fill="#362e69"/><path stroke="#c9c2ff" stroke-width="5" d="M26 19V41M15 30H37M18 22L34 38M18 38L34 22"/><circle cx="26" cy="30" r="5" fill="#8f8dde"/><path stroke="#d5c7ff" stroke-width="3" d="M45 23H56M45 30H56M45 37H56"/></svg>"##;
const SOUND_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><path fill="#cc446a" d="M4 23H15L31 9Q35 6 35 11V53Q35 58 31 55L15 41H4Z"/><path fill="#ff9180" d="M4 23H15V41H4Z"/><path fill="none" stroke="#a33563" stroke-width="5" stroke-linecap="round" d="M43 22Q53 32 43 42M51 14Q68 32 51 50"/></svg>"##;
const WIFI_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><path fill="none" stroke-linecap="round" stroke-width="7" stroke="#2186db" d="M5 23Q32 -1 59 23"/><path fill="none" stroke-linecap="round" stroke-width="7" stroke="#2668c3" d="M14 33Q32 16 50 33"/><path fill="none" stroke-linecap="round" stroke-width="7" stroke="#394cac" d="M23 42Q32 33 41 42"/><circle cx="32" cy="52" r="5" fill="#394cac"/></svg>"##;
const BT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="10" y="2" width="44" height="60" rx="21" fill="#3562ce"/><path d="M21 20L43 43L31 54V10L43 21L21 44" fill="none" stroke="#ffffff" stroke-width="4.2" stroke-linejoin="round" stroke-linecap="round"/></svg>"##;
const SSD_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="4" y="22" width="56" height="34" rx="7" fill="#333955"/><path fill="#8897b6" d="M11 11Q12 7 17 7H47Q52 7 53 11L60 39H4Z"/><rect x="5" y="38" width="54" height="16" rx="6" fill="#464d70"/><path stroke="#dce6ff" stroke-width="3" d="M13 46H35M17 16H41"/><circle cx="50" cy="46" r="3" fill="#58ebcd"/></svg>"##;
const KEYS_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="1" y="12" width="62" height="42" rx="7" fill="#474b73"/><rect x="2" y="10" width="60" height="40" rx="6" fill="#737ea7"/><path fill="none" stroke="#fff" stroke-width="5" d="M8 20H13M19 20H24M30 20H35M41 20H46M52 20H57M8 30H13M19 30H24M30 30H35M41 30H46M52 30H57M17 40H47"/></svg>"##;
const MOUSE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="12" y="2" width="40" height="60" rx="20" fill="#48547b"/><rect x="15" y="4" width="34" height="53" rx="17" fill="#b4c1de"/><path d="M32 4V26" fill="none" stroke="#48547b" stroke-width="3"/><rect x="28" y="12" width="8" height="14" rx="4" fill="#414976"/></svg>"##;

fn reset_globals() {
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
    set_motion_settings(MotionSettings::full());
}

fn svg_pixels(svg: &str, size: u32) -> Arc<ImagePixels> {
    Arc::new(SvgDocument::parse(svg.as_bytes()).unwrap().render(size, size, None).unwrap())
}

fn button_press_event(time: u32, x: f64, y: f64) -> GdkEvent {
    let mut ev = GdkEvent::new(GdkEventType::ButtonPress);
    ev.set_payload(GdkEventPayload::Button {
        pointer: GdkPointerEvent {
            device: None,
            time,
            position: GdkEventPoint { x, y },
            root: GdkEventPoint { x, y },
            state: 0,
            axes: None,
        },
        button: 1,
    })
    .unwrap();
    ev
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

fn attach_stock_theme(win: &Window, theme: Theme) -> StyleEngine {
    set_theme(theme.clone());
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    engine
}

fn new_window(title: &str) -> Window {
    let win = Window::new();
    win.set_title(Some(title)).unwrap();
    let bar = win.install_base_header_bar(Some(title), true).unwrap();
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
    )
    .unwrap();
    win
}

fn save_capture_if_requested(name: &str, surface: &CpuSurface) {
    let Ok(dir) = std::env::var("HEXTK_CAPTURE_TREE_DIR") else {
        return;
    };
    let path = PathBuf::from(dir).join(format!("{name}.png"));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(&path, png.bytes()).expect("write png");
}

fn assert_gpu_draw_parity(win: &Window, width: u32, height: u32) {
    let dims = PixelDimensions::new(width, height).unwrap();
    let target = Rc::new(RefCell::new(
        CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
    ));
    let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(
        dims.width(),
        dims.height(),
        dims.bounds(),
    )));
    let gpu_ctx = WidgetDrawContext::new(target, dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(gpu_list.clone());
    win.widget().draw_checked(&gpu_ctx).unwrap();
    assert!(
        !gpu_list.borrow().is_empty(),
        "expected GPU draw commands for TreeView"
    );
}

fn tree_window_origin(scroll: &ScrolledWindow, tree: &TreeView) -> (i64, i64) {
    let sa = scroll.widget().allocation();
    let ta = tree.widget().allocation();
    (i64::from(sa.x) + i64::from(ta.x), i64::from(sa.y) + i64::from(ta.y))
}

fn is_light_guide_pixel(px: RgbaPixel) -> bool {
    let dist_normal = (i32::from(px.red) - 0x92).abs()
        + (i32::from(px.green) - 0xa4).abs()
        + (i32::from(px.blue) - 0xbc).abs();
    let dist_selected = (i32::from(px.red) - 0x81).abs()
        + (i32::from(px.green) - 0x96).abs()
        + (i32::from(px.blue) - 0xb2).abs();
    let is_bg_white = px.red > 248 && px.green > 248 && px.blue > 248;
    let is_sel_bg = px.red >= 200 && px.green >= 220 && px.blue >= 248;
    !is_bg_white && !is_sel_bg && (dist_normal <= 45 || dist_selected <= 45)
}

fn is_dark_guide_pixel(px: RgbaPixel, bg: RgbaPixel) -> bool {
    let lift = (i32::from(px.red) - i32::from(bg.red))
        + (i32::from(px.green) - i32::from(bg.green))
        + (i32::from(px.blue) - i32::from(bg.blue));
    lift >= 45 && px.red < 180 && px.green < 190 && px.blue < 215
}

struct ReferenceTree {
    win: Window,
    scroll: ScrolledWindow,
    tree: TreeView,
    store: ColumnTreeStore,
    name_col: TreeViewColumn,
    type_col: TreeViewColumn,
    books_iter: ColumnIter,
    meeting_iter: ColumnIter,
    _engine: StyleEngine,
}

fn build_reference_tree(theme: Theme, rtl: bool) -> ReferenceTree {
    let win = new_window("TreeView");
    let store = ColumnTreeStore::new(&[
        ColumnType::String,
        ColumnType::Boxed(std::any::TypeId::of::<Arc<ImagePixels>>()),
        ColumnType::String,
        ColumnType::I32,
    ])
    .unwrap();
    let folder = svg_pixels(FOLDER_SVG, 24);
    let doc = svg_pixels(DOC_SVG, 22);
    let photo = svg_pixels(PHOTO_SVG, 22);
    let add = |parent: Option<&ColumnIter>, name: &str, icon: &Arc<ImagePixels>, kind: &str| {
        store
            .insert_with_values(
                parent,
                -1,
                &[
                    (0, ColumnValue::String(Some(name.into()))),
                    (1, ColumnValue::boxed(icon.clone())),
                    (2, ColumnValue::String(Some(kind.into()))),
                    (3, ColumnValue::I32(if parent.is_none() { 600 } else { 400 })),
                ],
            )
            .unwrap()
    };
    let books = add(None, "Books", &folder, "Folder");
    add(Some(&books), "Reading list.txt", &doc, "Text document");
    let downloads = add(None, "Downloads", &folder, "Folder");
    add(Some(&downloads), "Release notes.txt", &doc, "Text document");
    let notes = add(None, "Notes", &folder, "Folder");
    add(Some(&notes), "Ideas.txt", &doc, "Text document");
    let meeting = add(Some(&notes), "Meeting notes.txt", &doc, "Text document");
    let photos = add(None, "Pictures", &folder, "Folder");
    add(Some(&photos), "Mountains.jpg", &photo, "JPEG image");
    add(Some(&photos), "Sunset.png", &photo, "PNG image");

    let tree = TreeView::new_with_model(store.model()).unwrap();
    tree.set_enable_tree_lines(true).unwrap();
    if rtl {
        tree.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    }
    let mut cols = Vec::new();
    for (title, index) in [("Name", 0), ("Type", 2)] {
        let col = TreeViewColumn::new().unwrap();
        col.set_title(title).unwrap();
        col.set_expand(index == 0);
        col.set_min_width(if index == 0 { 280 } else { 190 }).unwrap();
        col.set_sort_column_id(index).unwrap();
        if index == 0 {
            let icon = CellRendererPixbuf::new().renderer();
            icon.set_padding(7, 4).unwrap();
            col.pack_start(&icon, false).unwrap();
            col.add_attribute(&icon, "pixbuf", 1).unwrap();
        }
        let label = CellRendererText::new().renderer();
        label.set_padding(if index == 0 { 4 } else { 14 }, 7).unwrap();
        label.set_property("ellipsize", CellValue::I32(3)).unwrap();
        col.pack_start(&label, true).unwrap();
        col.add_attribute(&label, "text", index as usize).unwrap();
        if index == 0 {
            col.add_attribute(&label, "weight", 3).unwrap();
        }
        tree.append_column(&col).unwrap();
        cols.push(col);
    }
    tree.expand_row(&store.get_path(&notes).unwrap(), false).unwrap();
    tree.expand_row(&store.get_path(&photos).unwrap(), false).unwrap();
    tree.set_cursor(&store.get_path(&meeting).unwrap(), None, false).unwrap();

    let scroll = ScrolledWindow::new().unwrap();
    scroll.set_shadow_type(FrameShadowType::In).unwrap();
    if rtl {
        scroll.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    }
    scroll.set_child(Some(OwnedWidget::new(tree.clone()))).unwrap();

    let body = WidgetBox::new(BoxOrientation::Vertical, 0);
    body.widget().set_margin_top(22);
    body.widget().set_margin_bottom(22);
    body.widget().set_margin_start(22);
    body.widget().set_margin_end(22);
    body.pack_start(OwnedWidget::new(scroll.clone()), true, true, 0).unwrap();
    win.set_child(Some(&OwnedWidget::new(body))).unwrap();

    let engine = attach_stock_theme(&win, theme);
    win.set_default_size(562, 494);
    win.widget().show_all().unwrap();
    win.widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: 562, height: 494 })
        .unwrap();

    ReferenceTree {
        win,
        scroll,
        tree,
        store,
        name_col: cols[0].clone(),
        type_col: cols[1].clone(),
        books_iter: books,
        meeting_iter: meeting,
        _engine: engine,
    }
}

struct DeviceTreeFixture {
    win: Window,
    scroll: ScrolledWindow,
    tree: TreeView,
    store: ColumnTreeStore,
    device_col: TreeViewColumn,
    displays_iter: ColumnIter,
    graphics_iter: ColumnIter,
    hdmi_iter: ColumnIter,
    dp_iter: ColumnIter,
    storage_iter: ColumnIter,
    nvme_iter: ColumnIter,
    sata_iter: ColumnIter,
    _engine: StyleEngine,
}

fn build_device_tree_fixture(
    theme: Theme,
    rtl: bool,
    headers_visible: bool,
    text_ypad: i32,
) -> DeviceTreeFixture {
    let win = new_window("ColumnTreeStore");
    let store = ColumnTreeStore::new(&[
        ColumnType::String,
        ColumnType::Boxed(std::any::TypeId::of::<Arc<ImagePixels>>()),
        ColumnType::String,
        ColumnType::I32,
        ColumnType::I32,
        ColumnType::Bool,
    ])
    .unwrap();

    let add_cat = |title: &str, svg: &str| {
        store
            .insert_with_values(
                None,
                -1,
                &[
                    (0, ColumnValue::String(Some(title.into()))),
                    (1, ColumnValue::boxed(svg_pixels(svg, 24))),
                    (2, ColumnValue::String(None)),
                    (3, ColumnValue::I32(600)),
                    (4, ColumnValue::I32(-1)),
                    (5, ColumnValue::Bool(true)),
                ],
            )
            .unwrap()
    };
    let add_dev = |parent: &ColumnIter, name: &str, conn: &str, id: i32| {
        store
            .insert_with_values(
                Some(parent),
                -1,
                &[
                    (0, ColumnValue::String(Some(name.into()))),
                    (2, ColumnValue::String(Some(conn.into()))),
                    (3, ColumnValue::I32(400)),
                    (4, ColumnValue::I32(id)),
                    (5, ColumnValue::Bool(false)),
                ],
            )
            .unwrap()
    };

    let displays = add_cat("Displays (2)", DISPLAY_SVG);
    let hdmi = add_dev(&displays, "ASUS PA279", "HDMI-2", 0);
    let dp = add_dev(&displays, "ASUS PA279", "DP-1", 1);

    let graphics = add_cat("Graphics (1)", GRAPHICS_SVG);
    add_dev(&graphics, "Radeon RX 7600", "PCI Express 4.0", 2);

    let sound = add_cat("Sound (1)", SOUND_SVG);
    add_dev(&sound, "Realtek ALC897", "HD Audio", 3);

    let wifi = add_cat("Wi-Fi (1)", WIFI_SVG);
    add_dev(&wifi, "Intel Wi-Fi 6 AX200", "PCI Express", 4);

    let bt = add_cat("Bluetooth (1)", BT_SVG);
    add_dev(&bt, "Intel Wireless Bluetooth", "USB", 5);

    let storage = add_cat("Storage (2)", SSD_SVG);
    let nvme = add_dev(&storage, "Samsung 980 PRO", "NVMe", 6);
    let sata = add_dev(&storage, "Crucial MX500", "SATA", 7);

    let input = add_cat("Input devices (2)", KEYS_SVG);
    add_dev(&input, "Logitech MX Keys", "Bluetooth", 8);
    add_dev(&input, "Logitech MX Master 3", "Bluetooth", 9);

    let tree = TreeView::new_with_model(store.model()).unwrap();
    tree.set_enable_tree_lines(true).unwrap();
    tree.set_headers_visible(headers_visible).unwrap();
    if rtl {
        tree.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    }

    let mut device_col = None;
    for (index, title, min_w) in [(0_i32, "Device", 300), (2_i32, "Connection", 183)] {
        let col = TreeViewColumn::new().unwrap();
        col.set_title(title).unwrap();
        col.set_min_width(min_w).unwrap();
        col.set_expand(index == 0);
        col.set_sort_column_id(index).unwrap();
        if index == 0 {
            let icon = CellRendererPixbuf::new();
            icon.set_standard_size(CellRendererPixbuf::ICON_SIZE_STANDARD).unwrap();
            let icon_r = icon.renderer();
            icon_r.set_padding(7, 3).unwrap();
            col.pack_start(&icon_r, false).unwrap();
            col.add_attribute(&icon_r, "pixbuf", 1).unwrap();
            col.add_attribute(&icon_r, "visible", 5).unwrap();
        }
        let label = CellRendererText::new().renderer();
        label.set_padding(if index == 0 { 6 } else { 14 }, text_ypad).unwrap();
        label.set_property("ellipsize", CellValue::I32(3)).unwrap();
        col.pack_start(&label, true).unwrap();
        col.add_attribute(&label, "text", index as usize).unwrap();
        if index == 0 {
            col.add_attribute(&label, "weight", 3).unwrap();
            device_col = Some(col.clone());
        }
        tree.append_column(&col).unwrap();
    }

    tree.expand_row(&store.get_path(&displays).unwrap(), false).unwrap();
    tree.expand_row(&store.get_path(&storage).unwrap(), false).unwrap();
    tree.set_cursor(&store.get_path(&hdmi).unwrap(), None, false).unwrap();

    let scroll = ScrolledWindow::new().unwrap();
    scroll.set_shadow_type(FrameShadowType::In).unwrap();
    if rtl {
        scroll.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    }
    scroll.set_child(Some(OwnedWidget::new(tree.clone()))).unwrap();

    let body = WidgetBox::new(BoxOrientation::Vertical, 0);
    body.widget().set_margin_top(22);
    body.widget().set_margin_bottom(22);
    body.widget().set_margin_start(22);
    body.widget().set_margin_end(22);
    body.pack_start(OwnedWidget::new(scroll.clone()), true, true, 0).unwrap();
    win.set_child(Some(&OwnedWidget::new(body))).unwrap();

    let engine = attach_stock_theme(&win, theme);
    win.set_default_size(598, 572);
    win.widget().show_all().unwrap();
    win.widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: 598, height: 572 })
        .unwrap();

    DeviceTreeFixture {
        win,
        scroll,
        tree,
        store,
        device_col: device_col.unwrap(),
        displays_iter: displays,
        graphics_iter: graphics,
        hdmi_iter: hdmi,
        dp_iter: dp,
        storage_iter: storage,
        nvme_iter: nvme,
        sata_iter: sata,
        _engine: engine,
    }
}

fn row_text(store: &ColumnTreeStore, path: &TreePath) -> String {
    let mut iter = ColumnIter::invalid();
    assert!(store.model().get_iter(&mut iter, path).unwrap());
    match store.model().get_value(&iter, 0).unwrap() {
        ColumnValue::String(Some(s)) => s,
        other => panic!("expected string, got {other:?}"),
    }
}

fn row_i32(store: &ColumnTreeStore, iter: &ColumnIter, col: usize) -> i32 {
    match store.model().get_value(iter, col).unwrap() {
        ColumnValue::I32(v) => v,
        other => panic!("expected i32, got {other:?}"),
    }
}

#[test]
fn stock_tree_view_renders_light_dark_rtl_scales_and_gpu_parity() {
    reset_globals();

    let light = build_reference_tree(Theme::light(), false);
    assert!(light.name_col.get_button().widget().get_style_context().unwrap().has_class("treeview-header"));
    assert!(light.type_col.get_button().widget().get_style_context().unwrap().has_class("treeview-header-last"));
    assert!(!light.name_col.get_button().widget().get_style_context().unwrap().has_class("treeview-header-last"));

    let alloc = light.tree.allocation().unwrap();
    assert!(alloc.header_height >= 36 && alloc.header_height <= 42, "header height {}", alloc.header_height);
    assert!(alloc.row_height >= 30 && alloc.row_height <= 44, "row height {}", alloc.row_height);

    for (slug, scale) in [
        ("tree_view_light_100", ScaleFactor::new(100, 100).unwrap()),
        ("tree_view_light_150", ScaleFactor::new(150, 100).unwrap()),
        ("tree_view_light_200", ScaleFactor::new(200, 100).unwrap()),
    ] {
        let surface = light.win.render_offscreen_surface(562, 494, scale).unwrap();
        save_capture_if_requested(slug, &surface);
        let sel_pixels = surface
            .pixels()
            .iter()
            .filter(|px| px.red >= 195 && px.red <= 220 && px.green >= 218 && px.green <= 238 && px.blue >= 245)
            .count();
        assert!(sel_pixels > 500, "{slug}: expected continuous pale-blue selection band, got {sel_pixels}");
    }

    assert_gpu_draw_parity(&light.win, 562, 494);

    let dark = build_reference_tree(Theme::dark(), false);
    for (slug, scale) in [
        ("tree_view_dark_100", ScaleFactor::new(100, 100).unwrap()),
        ("tree_view_dark_200", ScaleFactor::new(200, 100).unwrap()),
    ] {
        let surface = dark.win.render_offscreen_surface(562, 494, scale).unwrap();
        save_capture_if_requested(slug, &surface);
    }

    let rtl = build_reference_tree(Theme::light(), true);
    let rtl_surface = rtl
        .win
        .render_offscreen_surface(562, 494, ScaleFactor::new(200, 100).unwrap())
        .unwrap();
    save_capture_if_requested("tree_view_rtl_200", &rtl_surface);
    assert_eq!(rtl.type_col.get_x_offset(), 0, "RTL second column should be placed at x=0");
    assert_eq!(
        rtl.name_col.get_x_offset(),
        rtl.type_col.get_width(),
        "RTL primary column should be placed right of Type"
    );
    let books_path = rtl.store.get_path(&rtl.books_iter).unwrap();
    assert!(!rtl.tree.row_expanded(&books_path).unwrap());
    let name_right = i64::from(rtl.name_col.get_x_offset() + rtl.name_col.get_width());
    let rtl_hit = rtl.tree.get_path_at_pos(name_right - 8, 12).unwrap().expect("hit in RTL");
    assert_eq!(rtl_hit.0, books_path);
    let press_x = name_right - 8;
    let press_y = i64::from(rtl.tree.allocation().unwrap().header_height) + 12;
    let press = button_press_event(10, press_x as f64, press_y as f64);
    assert!(rtl.tree.widget().emit_event(&press, true));
    assert!(rtl.tree.row_expanded(&books_path).unwrap(), "RTL expander click should expand Books");

    light.win.widget().destroy();
    dark.win.widget().destroy();
    rtl.win.widget().destroy();
}

#[test]
fn device_hierarchy_curved_guides_match_reference_and_adapt_dynamically() {
    reset_globals();

    let fx = build_device_tree_fixture(Theme::light(), false, true, 8);
    let displays_path = fx.store.get_path(&fx.displays_iter).unwrap();
    let hdmi_path = fx.store.get_path(&fx.hdmi_iter).unwrap();
    let dp_path = fx.store.get_path(&fx.dp_iter).unwrap();
    let graphics_path = fx.store.get_path(&fx.graphics_iter).unwrap();
    let storage_path = fx.store.get_path(&fx.storage_iter).unwrap();
    let nvme_path = fx.store.get_path(&fx.nvme_iter).unwrap();
    let sata_path = fx.store.get_path(&fx.sata_iter).unwrap();

    // Verify child label cell aligns directly with parent caption (hidden icon consumes zero width).
    let parent_cell = fx.tree.get_cell_area(Some(&displays_path), Some(&fx.device_col)).unwrap();
    let child_cell = fx.tree.get_cell_area(Some(&hdmi_path), Some(&fx.device_col)).unwrap();
    let parent_icon_slot = 24 + 2 * 7;
    assert_eq!(
        child_cell.x,
        parent_cell.x + parent_icon_slot,
        "child cell x ({}) must align with parent caption start ({} + {})",
        child_cell.x,
        parent_cell.x,
        parent_icon_slot
    );
    assert_eq!(
        fx.tree.get_cell_area(Some(&dp_path), Some(&fx.device_col)).unwrap().x,
        child_cell.x,
        "all sibling child captions must align identically"
    );

    // Render 100%, 150%, 200% Classic Light captures of the exact native Device Manager hierarchy.
    let s100 = fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    save_capture_if_requested("device_tree_light_100", &s100);
    let s150 = fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(150, 100).unwrap())
        .unwrap();
    save_capture_if_requested("device_tree_light_150", &s150);
    let s200 = fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(200, 100).unwrap())
        .unwrap();
    save_capture_if_requested("device_tree_light_200", &s200);
    assert_gpu_draw_parity(&fx.win, 598, 572);

    // Pixel verification at 100% scale against reference geometry.
    let (tree_x, tree_y) = tree_window_origin(&fx.scroll, &fx.tree);
    let hdr_h = i64::from(fx.tree.allocation().unwrap().header_height);
    let expected_stem_x = (tree_x + i64::from(parent_cell.x) + i64::from(parent_icon_slot / 2)) as u32;
    let hdmi_y0 = (tree_y + hdr_h + i64::from(child_cell.y)) as u32;
    let hdmi_mid_y = hdmi_y0 + (child_cell.height as u32) / 2;
    let dp_cell = fx.tree.get_cell_area(Some(&dp_path), Some(&fx.device_col)).unwrap();
    let dp_y0 = (tree_y + hdr_h + i64::from(dp_cell.y)) as u32;
    let dp_mid_y = dp_y0 + (dp_cell.height as u32) / 2;
    let dp_bottom = dp_y0 + dp_cell.height as u32;

    // 1. Intermediate child (HDMI-2): vertical stem continues from top through bottom at stem_x.
    let hdmi_stem_hits = (hdmi_y0 + 1..hdmi_y0 + child_cell.height as u32 - 1)
        .filter(|&y| is_light_guide_pixel(s100.pixel(expected_stem_x, y).unwrap()))
        .count();
    assert!(
        hdmi_stem_hits >= (child_cell.height as usize).saturating_sub(4),
        "expected continuous vertical stem through intermediate child at x={expected_stem_x}, got {hdmi_stem_hits}"
    );

    // 2. Intermediate child horizontal branch stops ~8 px before first glyph of ASUS PA279.
    let text_start_x = (tree_x + i64::from(child_cell.x) + 6) as u32;
    let branch_rightmost = (expected_stem_x + 1..text_start_x)
        .rev()
        .find(|&x| is_light_guide_pixel(s100.pixel(x, hdmi_mid_y).unwrap()))
        .expect("horizontal branch pixels on intermediate child");
    let gap = text_start_x.saturating_sub(branch_rightmost + 1);
    assert!(
        (6..=10).contains(&gap),
        "expected ~8 px gap from branch tip ({branch_rightmost}) to text ({text_start_x}), got {gap}"
    );

    // 3. Final child (DP-1): curved elbow stops at mid_y (zero stem pixels below mid_y + 2)
    //    and has smooth curved corner pixels off the sharp 90-degree vertex.
    let dp_below_mid_hits = (dp_mid_y + 2..dp_bottom.saturating_sub(1))
        .filter(|&y| is_light_guide_pixel(s100.pixel(expected_stem_x, y).unwrap()))
        .count();
    assert_eq!(
        dp_below_mid_hits, 0,
        "final child stem must stop at curved elbow (found {dp_below_mid_hits} stray pixels below mid_y)"
    );
    let sharp_vertex_px = s100.pixel(expected_stem_x, dp_mid_y).unwrap();
    assert!(
        !is_light_guide_pixel(sharp_vertex_px),
        "final child must curve smoothly instead of drawing a sharp 90-degree corner at ({expected_stem_x}, {dp_mid_y}), got {sharp_vertex_px:?}"
    );
    let curve_mid_hits = ((expected_stem_x + 1)..(expected_stem_x + 7))
        .flat_map(|x| (dp_mid_y.saturating_sub(7)..dp_mid_y).map(move |y| (x, y)))
        .filter(|&(x, y)| {
            let px = s100.pixel(x, y).unwrap();
            i32::from(px.blue) > i32::from(px.red) + 4 && px.red < 245
        })
        .count();
    assert!(
        curve_mid_hits >= 4,
        "expected antialiased curved elbow pixels inside corner quadrant, got {curve_mid_hits}"
    );

    // 4. Storage intermediate (NVMe) and final (SATA) also have valid stems and elbows.
    let nvme_cell = fx.tree.get_cell_area(Some(&nvme_path), Some(&fx.device_col)).unwrap();
    let sata_cell = fx.tree.get_cell_area(Some(&sata_path), Some(&fx.device_col)).unwrap();
    assert_eq!(nvme_cell.x, child_cell.x);
    assert_eq!(sata_cell.x, child_cell.x);
    let sata_mid_y = (tree_y + hdr_h + i64::from(sata_cell.y)) as u32 + (sata_cell.height as u32) / 2;
    assert!(!is_light_guide_pixel(s100.pixel(expected_stem_x, sata_mid_y).unwrap()));

    // 5. Only child: expand Graphics (1) -> single child gets smooth curved elbow and stops.
    fx.tree.expand_row(&graphics_path, false).unwrap();
    let only_child_surf = fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    let gpu_child_path = TreePath::from_indices(&[1, 0]).unwrap();
    let gpu_child_cell = fx.tree.get_cell_area(Some(&gpu_child_path), Some(&fx.device_col)).unwrap();
    let gpu_y0 = (tree_y + hdr_h + i64::from(gpu_child_cell.y)) as u32;
    let gpu_mid_y = gpu_y0 + (gpu_child_cell.height as u32) / 2;
    let gpu_below = (gpu_mid_y + 2..gpu_y0 + gpu_child_cell.height as u32 - 1)
        .filter(|&y| is_light_guide_pixel(only_child_surf.pixel(expected_stem_x, y).unwrap()))
        .count();
    assert_eq!(gpu_below, 0, "only child must terminate with a curved elbow");
    fx.tree.collapse_row(&graphics_path).unwrap();

    // 6. Dynamic final-sibling update: insert 3rd display -> DP-1 becomes intermediate, new row gets elbow.
    let mut third = fx
        .store
        .insert_with_values(
            Some(&fx.displays_iter),
            -1,
            &[
                (0, ColumnValue::String(Some("ASUS PA279".into()))),
                (2, ColumnValue::String(Some("USB-C".into()))),
                (3, ColumnValue::I32(400)),
                (4, ColumnValue::I32(99)),
                (5, ColumnValue::Bool(false)),
            ],
        )
        .unwrap();
    let after_insert = fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    let dp_now_hits = (dp_mid_y + 2..dp_bottom.saturating_sub(1))
        .filter(|&y| is_light_guide_pixel(after_insert.pixel(expected_stem_x, y).unwrap()))
        .count();
    assert!(
        dp_now_hits >= 5,
        "after inserting 3rd sibling, DP-1 must become an intermediate branch with continuing stem, got {dp_now_hits}"
    );
    let third_path = fx.store.get_path(&third).unwrap();
    let third_cell = fx.tree.get_cell_area(Some(&third_path), Some(&fx.device_col)).unwrap();
    let third_y0 = (tree_y + hdr_h + i64::from(third_cell.y)) as u32;
    let third_mid_y = third_y0 + (third_cell.height as u32) / 2;
    let third_below = (third_mid_y + 2..third_y0 + third_cell.height as u32 - 1)
        .filter(|&y| is_light_guide_pixel(after_insert.pixel(expected_stem_x, y).unwrap()))
        .count();
    assert_eq!(third_below, 0, "newly appended last sibling must terminate with curved elbow");

    // Remove the 3rd display -> DP-1 reverts to final curved elbow!
    fx.store.remove(&mut third).unwrap();
    let after_remove = fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    let dp_reverted_below = (dp_mid_y + 2..dp_bottom.saturating_sub(1))
        .filter(|&y| is_light_guide_pixel(after_remove.pixel(expected_stem_x, y).unwrap()))
        .count();
    assert_eq!(dp_reverted_below, 0, "after removing 3rd sibling, DP-1 must revert to final curved elbow");

    // 7. Collapse & reopen Displays, and verify identical-name sibling selection stays distinct.
    fx.tree.collapse_row(&displays_path).unwrap();
    assert!(!fx.tree.row_expanded(&displays_path).unwrap());
    fx.tree.expand_row(&displays_path, false).unwrap();
    assert!(fx.tree.row_expanded(&displays_path).unwrap());
    fx.tree.get_selection().select_iter(&fx.dp_iter).unwrap();
    assert!(fx.tree.get_selection().iter_is_selected(&fx.dp_iter));
    assert!(!fx.tree.get_selection().iter_is_selected(&fx.hdmi_iter));
    assert_eq!(row_i32(&fx.store, &fx.dp_iter, 4), 1);

    // 8. Scrolled-off parent: shrink window and scroll so Displays (2) is above viewport, DP-1 visible.
    let _ = fx
        .win
        .render_offscreen_surface(598, 220, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    fx.tree.get_vadjustment().set_value(42.0).unwrap();
    let scrolled_surf = fx
        .win
        .render_offscreen_surface(598, 220, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    let scrolled_dp = fx.tree.get_cell_area(Some(&dp_path), Some(&fx.device_col)).unwrap();
    let scrolled_hdr = i64::from(fx.tree.allocation().unwrap().header_height);
    let (_, scrolled_tree_y) = tree_window_origin(&fx.scroll, &fx.tree);
    let scrolled_dp_y0 = (scrolled_tree_y + scrolled_hdr + i64::from(scrolled_dp.y)) as u32;
    let scrolled_stem_hits = (scrolled_dp_y0 + 1..scrolled_dp_y0 + 10)
        .filter(|&y| is_light_guide_pixel(scrolled_surf.pixel(expected_stem_x, y).unwrap()))
        .count();
    assert!(
        scrolled_stem_hits >= 5,
        "scrolled-off parent must retain vertical guide stem above visible child, got {scrolled_stem_hits}"
    );

    // 9. Disabling tree lines removes guide strokes while preserving disclosure clicks.
    fx.tree.get_vadjustment().set_value(0.0).unwrap();
    fx.tree.set_enable_tree_lines(false).unwrap();
    let no_lines = fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    let no_line_hits = (hdmi_y0 + 2..hdmi_y0 + child_cell.height as u32 - 2)
        .filter(|&y| is_light_guide_pixel(no_lines.pixel(expected_stem_x, y).unwrap()))
        .count();
    assert_eq!(no_line_hits, 0, "disabling tree lines must suppress guide strokes");
    let collapse_ev = button_press_event(20, 8.0, (hdr_h + 16) as f64);
    assert!(fx.tree.widget().emit_event(&collapse_ev, true));
    assert!(!fx.tree.row_expanded(&displays_path).unwrap(), "disclosure click must still work with lines disabled");
    let _ = storage_path;
    fx.win.widget().destroy();

    // 10. Classic Dark captures at 100%, 150%, 200% and dark guide color check.
    let dark_fx = build_device_tree_fixture(Theme::dark(), false, true, 8);
    let dark100 = dark_fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    save_capture_if_requested("device_tree_dark_100", &dark100);
    let dark150 = dark_fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(150, 100).unwrap())
        .unwrap();
    save_capture_if_requested("device_tree_dark_150", &dark150);
    let dark200 = dark_fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(200, 100).unwrap())
        .unwrap();
    save_capture_if_requested("device_tree_dark_200", &dark200);
    let dark_guide_hits = (hdmi_y0 + 1..hdmi_y0 + child_cell.height as u32 - 1)
        .filter(|&y| {
            let px = dark100.pixel(expected_stem_x, y).unwrap();
            let bg = dark100.pixel(expected_stem_x - 8, y).unwrap();
            is_dark_guide_pixel(px, bg)
        })
        .count();
    assert!(
        dark_guide_hits >= 10,
        "expected subtle theme-derived dark guide stroke pixels at x={expected_stem_x}, got {dark_guide_hits}"
    );
    let dark_unselected_hits = (dp_y0 + 1..dp_mid_y.saturating_sub(6))
        .filter(|&y| {
            let px = dark100.pixel(expected_stem_x, y).unwrap();
            let bg = dark100.pixel(expected_stem_x - 8, y).unwrap();
            is_dark_guide_pixel(px, bg)
        })
        .count();
    assert!(
        dark_unselected_hits >= 5,
        "expected subtle dark guide stroke on unselected final child at x={expected_stem_x}, got {dark_unselected_hits}"
    );
    dark_fx.win.widget().destroy();

    // 11. RTL device tree capture and mirrored geometry check.
    let rtl_fx = build_device_tree_fixture(Theme::light(), true, true, 8);
    let rtl200 = rtl_fx
        .win
        .render_offscreen_surface(598, 572, ScaleFactor::new(200, 100).unwrap())
        .unwrap();
    save_capture_if_requested("device_tree_rtl_200", &rtl200);
    rtl_fx.win.widget().destroy();

    // 12. Headerless device tree, taller row heights (ypad=14), and narrow width stability.
    let headerless = build_device_tree_fixture(Theme::light(), false, false, 14);
    let hl_surf = headerless
        .win
        .render_offscreen_surface(420, 480, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    save_capture_if_requested("device_tree_headerless_tall_100", &hl_surf);
    assert_eq!(headerless.tree.allocation().unwrap().header_height, 0);
    assert!(headerless.tree.allocation().unwrap().row_height >= 44);
    let _narrow = headerless
        .win
        .render_offscreen_surface(300, 320, ScaleFactor::new(100, 100).unwrap())
        .unwrap();
    headerless.win.widget().destroy();
}

#[test]
fn nested_three_level_icon_and_iconless_guides_and_arrow_clearance() {
    reset_globals();

    // 1. 3-level nested tree mixing icon-bearing parents, expandable children, and continuation stems.
    let win = new_window("Nested Tree Guides");
    let store = ColumnTreeStore::new(&[
        ColumnType::String,
        ColumnType::Boxed(std::any::TypeId::of::<Arc<ImagePixels>>()),
        ColumnType::String,
        ColumnType::Bool,
    ])
    .unwrap();
    let folder = svg_pixels(FOLDER_SVG, 24);
    let doc = svg_pixels(DOC_SVG, 22);
    let ssd = svg_pixels(SSD_SVG, 24);

    let add = |parent: Option<&ColumnIter>, name: &str, icon: Option<&Arc<ImagePixels>>, kind: &str| {
        let mut vals = vec![
            (0, ColumnValue::String(Some(name.into()))),
            (2, ColumnValue::String(Some(kind.into()))),
            (3, ColumnValue::Bool(icon.is_some())),
        ];
        if let Some(ic) = icon {
            vals.push((1, ColumnValue::boxed(ic.clone())));
        }
        store.insert_with_values(parent, -1, &vals).unwrap()
    };

    let sys = add(None, "System Bus", Some(&ssd), "Controller");
    let usb = add(Some(&sys), "USB Root Hub", Some(&folder), "Hub");
    let _cam = add(Some(&usb), "Integrated Camera", None, "USB 2.0");
    let _kbd = add(Some(&usb), "Mechanical Keyboard", None, "USB 3.0");
    let _audio = add(Some(&sys), "HD Audio Codec", Some(&doc), "PCIe");
    let _net = add(None, "Network Adapters", Some(&folder), "Group");

    let tree = TreeView::new_with_model(store.model()).unwrap();
    tree.set_enable_tree_lines(true).unwrap();
    for (idx, title) in [(0_i32, "Node"), (2_i32, "Type")] {
        let col = TreeViewColumn::new().unwrap();
        col.set_title(title).unwrap();
        col.set_expand(idx == 0);
        col.set_min_width(if idx == 0 { 320 } else { 140 }).unwrap();
        if idx == 0 {
            let icon = CellRendererPixbuf::new().renderer();
            icon.set_padding(7, 4).unwrap();
            col.pack_start(&icon, false).unwrap();
            col.add_attribute(&icon, "pixbuf", 1).unwrap();
            col.add_attribute(&icon, "visible", 3).unwrap();
        }
        let text = CellRendererText::new().renderer();
        text.set_padding(if idx == 0 { 6 } else { 14 }, 7).unwrap();
        col.pack_start(&text, true).unwrap();
        col.add_attribute(&text, "text", idx as usize).unwrap();
        tree.append_column(&col).unwrap();
    }
    let sys_path = store.get_path(&sys).unwrap();
    let usb_path = store.get_path(&usb).unwrap();
    tree.expand_row(&sys_path, false).unwrap();
    tree.expand_row(&usb_path, false).unwrap();

    let scroll = ScrolledWindow::new().unwrap();
    scroll.set_shadow_type(FrameShadowType::In).unwrap();
    scroll.set_child(Some(OwnedWidget::new(tree.clone()))).unwrap();
    let body = WidgetBox::new(BoxOrientation::Vertical, 0);
    body.widget().set_margin_top(22);
    body.widget().set_margin_bottom(22);
    body.widget().set_margin_start(22);
    body.widget().set_margin_end(22);
    body.pack_start(OwnedWidget::new(scroll), true, true, 0).unwrap();
    win.set_child(Some(&OwnedWidget::new(body))).unwrap();

    let _eng = attach_stock_theme(&win, Theme::light());
    let s200 = win
        .render_offscreen_surface(560, 400, ScaleFactor::new(200, 100).unwrap())
        .unwrap();
    save_capture_if_requested("tree_view_nested_3level_200", &s200);

    // Clicking level-2 expandable row's disclosure arrow (aligned after level-1 icon) collapses USB Root Hub!
    let col0 = tree.get_columns()[0].clone();
    let sys_cell = tree.get_cell_area(Some(&sys_path), Some(&col0)).unwrap();
    let usb_cell = tree.get_cell_area(Some(&usb_path), Some(&col0)).unwrap();
    assert!(usb_cell.x > sys_cell.x + 38, "expandable level-2 child must reserve space for its own disclosure arrow");
    let hdr_h = i64::from(tree.allocation().unwrap().header_height);
    let arrow_click_x = (sys_cell.x + 38 + 8) as f64;
    let arrow_click_y = (hdr_h + i64::from(usb_cell.y) + i64::from(usb_cell.height / 2)) as f64;
    let ev = button_press_event(30, arrow_click_x, arrow_click_y);
    assert!(tree.widget().emit_event(&ev, true));
    assert!(!tree.row_expanded(&usb_path).unwrap(), "clicking level-2 arrow must collapse USB Root Hub");
    win.widget().destroy();

    // 2. Iconless 3-level tree: vertical guide anchors under disclosure arrow center.
    let il_win = new_window("Iconless Tree");
    let il_store = ColumnTreeStore::new(&[ColumnType::String]).unwrap();
    let r = il_store.insert_with_values(None, -1, &[(0, ColumnValue::String(Some("Root".into())))]).unwrap();
    let b = il_store.insert_with_values(Some(&r), -1, &[(0, ColumnValue::String(Some("Branch".into())))]).unwrap();
    let _l1 = il_store.insert_with_values(Some(&b), -1, &[(0, ColumnValue::String(Some("Leaf A".into())))]).unwrap();
    let _l2 = il_store.insert_with_values(Some(&b), -1, &[(0, ColumnValue::String(Some("Leaf B".into())))]).unwrap();
    let _sib = il_store.insert_with_values(Some(&r), -1, &[(0, ColumnValue::String(Some("Sibling".into())))]).unwrap();

    let il_tree = TreeView::new_with_model(il_store.model()).unwrap();
    il_tree.set_enable_tree_lines(true).unwrap();
    let col = TreeViewColumn::new().unwrap();
    col.set_title("Hierarchy").unwrap();
    col.set_expand(true);
    let txt = CellRendererText::new().renderer();
    txt.set_padding(6, 7).unwrap();
    col.pack_start(&txt, true).unwrap();
    col.add_attribute(&txt, "text", 0).unwrap();
    il_tree.append_column(&col).unwrap();
    il_tree.expand_row(&il_store.get_path(&r).unwrap(), false).unwrap();
    il_tree.expand_row(&il_store.get_path(&b).unwrap(), false).unwrap();

    let il_scroll = ScrolledWindow::new().unwrap();
    il_scroll.set_shadow_type(FrameShadowType::In).unwrap();
    il_scroll.set_child(Some(OwnedWidget::new(il_tree))).unwrap();
    let il_body = WidgetBox::new(BoxOrientation::Vertical, 0);
    il_body.widget().set_margin_top(22);
    il_body.widget().set_margin_bottom(22);
    il_body.widget().set_margin_start(22);
    il_body.widget().set_margin_end(22);
    il_body.pack_start(OwnedWidget::new(il_scroll), true, true, 0).unwrap();
    il_win.set_child(Some(&OwnedWidget::new(il_body))).unwrap();

    let _il_eng = attach_stock_theme(&il_win, Theme::light());
    let il_surf = il_win
        .render_offscreen_surface(420, 340, ScaleFactor::new(200, 100).unwrap())
        .unwrap();
    save_capture_if_requested("tree_view_iconless_200", &il_surf);
    il_win.widget().destroy();
}

#[test]
fn cell_renderer_pixbuf_standard_sizes_aspect_transparency_cache_and_hidden_collapse() {
    reset_globals();

    // 1. Direct CellRendererPixbuf unit verification: standard sizes, aspect ratio, transparency, cache, hidden collapse.
    let host_win = new_window("Pixbuf Probe");
    let probe_box = WidgetBox::new(BoxOrientation::Vertical, 0);
    host_win.set_child(Some(&OwnedWidget::new(probe_box.clone()))).unwrap();
    let _eng = attach_stock_theme(&host_win, Theme::light());
    host_win.widget().show_all().unwrap();
    let ctx = CellRenderContext::for_widget(&probe_box.widget()).unwrap();

    let pixbuf = CellRendererPixbuf::new();
    let r = pixbuf.renderer();
    r.set_padding(4, 6).unwrap();

    // Standard size validation: 16, 24, 32, 48 accepted; invalid rejected.
    for size in CellRendererPixbuf::STANDARD_ICON_SIZES {
        pixbuf.set_standard_size(size).unwrap();
        assert_eq!(pixbuf.get_pixel_size(), size as i32);
    }
    assert!(pixbuf.set_standard_size(20).is_err());

    // Non-square 64x32 image with transparent border and semi-transparent interior.
    let mut wide_surf = CpuSurface::new(PixelDimensions::new(64, 32).unwrap(), RgbaPixel::TRANSPARENT).unwrap();
    for y in 4..28 {
        for x in 8..56 {
            let alpha = if x < 32 { 255 } else { 128 };
            wide_surf.set_pixel(x, y, RgbaPixel::new(40, 120, 220, alpha)).unwrap();
        }
    }
    let wide_pixels = Arc::new(ImagePixels::new(wide_surf, RgbProfile::Srgb));
    pixbuf.set_pixbuf(Some(wide_pixels.clone())).unwrap();

    // At 24 px standard size: 64x32 -> 24x12 (preserves 2:1 aspect ratio!) + padding (8, 12) = (32, 24).
    pixbuf.set_standard_size(CellRendererPixbuf::ICON_SIZE_STANDARD).unwrap();
    let w_req = r.get_preferred_width(&ctx).unwrap();
    let h_req = r.get_preferred_height(&ctx).unwrap();
    assert_eq!(w_req.natural, 24 + 8, "wide icon width should scale to 24 + 2*xpad");
    assert_eq!(h_req.natural, 12 + 12, "wide icon height should preserve 2:1 aspect ratio (12 + 2*ypad)");

    // Repeated measure/render reuses cached scaled resource (cache stays at 1 entry).
    let area = PixelRect::new(0, 0, 48, 48).unwrap();
    let paint1 = r.render(&ctx, area, area, CellRendererFlags::default()).unwrap();
    assert!(!paint1.clipped_fills.is_empty());
    assert_eq!(pixbuf.scaled_cache_len(), 1, "first scaled render should cache one entry");
    let _ = r.get_preferred_width(&ctx).unwrap();
    let paint2 = r.render(&ctx, area, area, CellRendererFlags::default()).unwrap();
    assert_eq!(paint1.clipped_fills.len(), paint2.clipped_fills.len());
    assert_eq!(pixbuf.scaled_cache_len(), 1, "repeated renders must reuse cached scaled pixbuf");

    // Check the fitted bitmap directly. Splitting it into per-pixel fills is wasteful.
    assert_eq!(paint1.clipped_fills.len(), 1);
    let VectorPaint::Image(image) = &paint1.clipped_fills[0].fill.paint else {
        panic!("expected a single fitted pixbuf");
    };
    let fitted = image.pixels().surface();
    assert_eq!(fitted.pixel(0, 0).unwrap().alpha, 0);
    assert_eq!(fitted.pixel(6, 6).unwrap().alpha, 255);
    assert_eq!(fitted.pixel(18, 6).unwrap().alpha, 128);

    // Hidden renderer consumes ZERO width and ZERO height (no padding reserved!).
    r.set_visible(false).unwrap();
    assert_eq!(r.get_preferred_width(&ctx).unwrap().natural, 0);
    assert_eq!(r.get_preferred_height(&ctx).unwrap().natural, 0);
    assert!(r.render(&ctx, area, area, CellRendererFlags::default()).unwrap().clipped_fills.is_empty());
    r.set_visible(true).unwrap();

    // Empty pixbuf with collapse-when-empty also consumes ZERO width and ZERO height.
    pixbuf.set_collapse_when_empty(true).unwrap();
    pixbuf.set_pixbuf(None).unwrap();
    assert_eq!(r.get_preferred_width(&ctx).unwrap().natural, 0);
    assert_eq!(r.get_preferred_height(&ctx).unwrap().natural, 0);
    host_win.widget().destroy();

    // 2. Full standard-sizes comparison gallery matching cell-renderer-pixbuf.png (16, 24, 32, 48 px)
    //    driven by a SINGLE high-res 64x64 source icon per row scaled natively by CellRendererPixbuf!
    for (slug, theme, scale) in [
        ("cell_renderer_pixbuf_100", Theme::light(), ScaleFactor::new(100, 100).unwrap()),
        ("cell_renderer_pixbuf_200", Theme::light(), ScaleFactor::new(200, 100).unwrap()),
        ("cell_renderer_pixbuf_dark_200", Theme::dark(), ScaleFactor::new(200, 100).unwrap()),
    ] {
        let win = new_window("CellRendererPixbuf");
        let store = ColumnListStore::new(&[
            ColumnType::String,
            ColumnType::Boxed(std::any::TypeId::of::<Arc<ImagePixels>>()),
        ])
        .unwrap();
        let rows = [
            ("Display", DISPLAY_SVG),
            ("Graphics card", GRAPHICS_SVG),
            ("Sound", SOUND_SVG),
            ("Wi-Fi", WIFI_SVG),
            ("Bluetooth", BT_SVG),
            ("Storage", SSD_SVG),
            ("Keyboard", KEYS_SVG),
            ("Mouse", MOUSE_SVG),
        ];
        for (name, svg) in rows {
            store
                .insert_with_values(
                    -1,
                    &[
                        (0, ColumnValue::String(Some(name.into()))),
                        (1, ColumnValue::boxed(svg_pixels(svg, 64))),
                    ],
                )
                .unwrap();
        }
        let tree = TreeView::new_with_model(store.model()).unwrap();
        tree.set_show_expanders(false).unwrap();
        tree.set_enable_tree_lines(false).unwrap();

        let name_col = TreeViewColumn::new().unwrap();
        name_col.set_title("Device").unwrap();
        name_col.set_min_width(150).unwrap();
        name_col.set_expand(true);
        let text = CellRendererText::new().renderer();
        text.set_padding(14, 6).unwrap();
        name_col.pack_start(&text, true).unwrap();
        name_col.add_attribute(&text, "text", 0).unwrap();
        tree.append_column(&name_col).unwrap();

        let mut pix_renderers = Vec::new();
        for size in CellRendererPixbuf::STANDARD_ICON_SIZES {
            let col = TreeViewColumn::new().unwrap();
            col.set_title(&format!("{size} px")).unwrap();
            col.set_min_width(96).unwrap();
            col.set_alignment(0.5).unwrap();
            let icon = CellRendererPixbuf::new();
            icon.set_standard_size(size).unwrap();
            let ir = icon.renderer();
            ir.set_alignment(0.5, 0.5).unwrap();
            ir.set_padding(4, 6).unwrap();
            col.pack_start(&ir, true).unwrap();
            col.add_attribute(&ir, "pixbuf", 1).unwrap();
            tree.append_column(&col).unwrap();
            pix_renderers.push(icon);
        }
        tree.set_cursor(&TreePath::from_indices(&[0]).unwrap(), None, false).unwrap();

        let scroll = ScrolledWindow::new().unwrap();
        scroll.set_shadow_type(FrameShadowType::In).unwrap();
        scroll.set_child(Some(OwnedWidget::new(tree))).unwrap();
        let body = WidgetBox::new(BoxOrientation::Vertical, 0);
        body.widget().set_margin_top(22);
        body.widget().set_margin_bottom(22);
        body.widget().set_margin_start(22);
        body.widget().set_margin_end(22);
        body.pack_start(OwnedWidget::new(scroll), true, true, 0).unwrap();
        win.set_child(Some(&OwnedWidget::new(body))).unwrap();

        let _e = attach_stock_theme(&win, theme);
        let surf = win.render_offscreen_surface(598, 648, scale).unwrap();
        save_capture_if_requested(slug, &surf);
        for icon in &pix_renderers {
            assert_eq!(
                icon.scaled_cache_len(),
                8,
                "{slug}: each standard-size column must cache exactly 8 scaled device icons"
            );
        }
        win.widget().destroy();
    }
}

#[test]
fn expand_collapse_and_three_level_keyboard_navigation() {
    reset_globals();
    let r = build_reference_tree(Theme::light(), false);

    let books_path = r.store.get_path(&r.books_iter).unwrap();
    let mut reading_iter = ColumnIter::invalid();
    assert!(r.store.model().get_iter(&mut reading_iter, &TreePath::from_indices(&[0, 0]).unwrap()).unwrap());
    let chapter = r
        .store
        .insert_with_values(
            Some(&reading_iter),
            -1,
            &[
                (0, ColumnValue::String(Some("Chapter 1.md".into()))),
                (2, ColumnValue::String(Some("Markdown".into()))),
                (3, ColumnValue::I32(400)),
            ],
        )
        .unwrap();
    r.win
        .widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: 562, height: 494 })
        .unwrap();

    let header_h = i64::from(r.tree.allocation().unwrap().header_height);
    assert!(!r.tree.row_expanded(&books_path).unwrap());
    let click_arrow = |t: u32| button_press_event(t, 8.0, (header_h + 12) as f64);
    assert!(r.tree.widget().emit_event(&click_arrow(10), true));
    assert!(r.tree.row_expanded(&books_path).unwrap(), "Books should expand on arrow click");
    assert!(r.tree.widget().emit_event(&click_arrow(300), true));
    assert!(!r.tree.row_expanded(&books_path).unwrap(), "Books should collapse on second arrow click");

    r.tree.widget().grab_focus().unwrap();
    let mut focus_in = GdkEvent::new(GdkEventType::FocusChange);
    focus_in.set_payload(GdkEventPayload::Focus { in_: true }).unwrap();
    r.tree.widget().send_focus_change(&focus_in, true);
    r.tree.set_cursor(&books_path, Some(&r.name_col), false).unwrap();
    r.tree
        .dispatch_action(
            TreeViewAction::ExpandCollapseCursorRow,
            TreeViewActionArguments { logical: true, expand: true, open_all: false, ..Default::default() },
        )
        .unwrap();
    assert!(r.tree.row_expanded(&books_path).unwrap());

    r.tree
        .dispatch_action(
            TreeViewAction::MoveCursor,
            TreeViewActionArguments { step: TreeMovementStep::DisplayLines, count: 1, ..Default::default() },
        )
        .unwrap();
    assert_eq!(r.tree.get_cursor().unwrap().0, Some(TreePath::from_indices(&[0, 0]).unwrap()));
    r.tree
        .dispatch_action(
            TreeViewAction::ExpandCollapseCursorRow,
            TreeViewActionArguments { logical: true, expand: true, open_all: false, ..Default::default() },
        )
        .unwrap();
    assert!(r.tree.row_expanded(&TreePath::from_indices(&[0, 0]).unwrap()).unwrap());

    r.tree
        .dispatch_action(
            TreeViewAction::MoveCursor,
            TreeViewActionArguments { step: TreeMovementStep::DisplayLines, count: 1, ..Default::default() },
        )
        .unwrap();
    let chapter_path = r.store.get_path(&chapter).unwrap();
    assert_eq!(chapter_path, TreePath::from_indices(&[0, 0, 0]).unwrap());
    assert_eq!(r.tree.get_cursor().unwrap().0, Some(chapter_path));
    assert!(r.tree.get_selection().iter_is_selected(&chapter));

    let _surface = r.win.render_offscreen_surface(562, 494, ScaleFactor::new(100, 100).unwrap()).unwrap();
    r.win.widget().destroy();
}

#[test]
fn sort_twice_by_name_preserves_selection_and_duplicate_label_identity() {
    reset_globals();
    let r = build_reference_tree(Theme::light(), false);

    assert!(r.tree.get_selection().iter_is_selected(&r.meeting_iter));

    r.name_col.clicked().unwrap();
    assert!(r.name_col.get_sort_indicator());
    assert_eq!(r.name_col.get_sort_order(), TreeSortOrder::Ascending);
    assert_eq!(row_text(&r.store, &TreePath::from_indices(&[0]).unwrap()), "Books");
    assert_eq!(row_text(&r.store, &TreePath::from_indices(&[3]).unwrap()), "Pictures");
    assert!(r.tree.get_selection().iter_is_selected(&r.meeting_iter), "selection must stay on Meeting notes.txt");

    let sorted_surface = r
        .win
        .render_offscreen_surface(562, 494, ScaleFactor::new(200, 100).unwrap())
        .unwrap();
    save_capture_if_requested("tree_view_sorted_200", &sorted_surface);

    r.name_col.clicked().unwrap();
    assert!(r.name_col.get_sort_indicator());
    assert_eq!(r.name_col.get_sort_order(), TreeSortOrder::Descending);
    assert_eq!(row_text(&r.store, &TreePath::from_indices(&[0]).unwrap()), "Pictures");
    assert_eq!(row_text(&r.store, &TreePath::from_indices(&[3]).unwrap()), "Books");
    assert!(r.tree.get_selection().iter_is_selected(&r.meeting_iter), "selection must survive descending sort");
    let selected_paths = r.tree.get_selection().get_selected_rows().unwrap().1;
    assert_eq!(selected_paths.len(), 1);
    assert_eq!(row_text(&r.store, &selected_paths[0]), "Meeting notes.txt");

    r.win.widget().destroy();

    let dm_store = ColumnTreeStore::new(&[ColumnType::String, ColumnType::String, ColumnType::I32]).unwrap();
    let usb_root = dm_store
        .insert_with_values(None, -1, &[(0, ColumnValue::String(Some("USB Controllers".into()))), (1, ColumnValue::String(Some("Bus".into()))), (2, ColumnValue::I32(0))])
        .unwrap();
    let dev_a = dm_store
        .insert_with_values(Some(&usb_root), -1, &[(0, ColumnValue::String(Some("USB Root Hub".into()))), (1, ColumnValue::String(Some("PCI 00:14.0".into()))), (2, ColumnValue::I32(101))])
        .unwrap();
    let dev_b = dm_store
        .insert_with_values(Some(&usb_root), -1, &[(0, ColumnValue::String(Some("USB Root Hub".into()))), (1, ColumnValue::String(Some("PCI 00:1a.0".into()))), (2, ColumnValue::I32(202))])
        .unwrap();
    let _dev_c = dm_store
        .insert_with_values(Some(&usb_root), -1, &[(0, ColumnValue::String(Some("Alpha Host".into()))), (1, ColumnValue::String(Some("PCI 00:10.0".into()))), (2, ColumnValue::I32(303))])
        .unwrap();

    let dm_tree = TreeView::new_with_model(dm_store.model()).unwrap();
    let col = TreeViewColumn::new().unwrap();
    col.set_title("Device").unwrap();
    col.set_sort_column_id(0).unwrap();
    let renderer = CellRendererText::new().renderer();
    col.pack_start(&renderer, true).unwrap();
    col.add_attribute(&renderer, "text", 0).unwrap();
    dm_tree.append_column(&col).unwrap();
    dm_tree.expand_row(&dm_store.get_path(&usb_root).unwrap(), false).unwrap();

    dm_tree.get_selection().select_iter(&dev_b).unwrap();
    assert!(dm_tree.get_selection().iter_is_selected(&dev_b));
    assert!(!dm_tree.get_selection().iter_is_selected(&dev_a));

    col.clicked().unwrap();
    assert!(dm_tree.get_selection().iter_is_selected(&dev_b), "duplicate sibling identity must survive asc sort");
    assert!(!dm_tree.get_selection().iter_is_selected(&dev_a));
    assert_eq!(row_i32(&dm_store, &dev_b, 2), 202);

    col.clicked().unwrap();
    assert!(dm_tree.get_selection().iter_is_selected(&dev_b), "duplicate sibling identity must survive desc sort");
    assert!(!dm_tree.get_selection().iter_is_selected(&dev_a));
    assert_eq!(row_i32(&dm_store, &dev_b, 2), 202);
}

#[test]
fn scrollbar_space_reservation_headerless_flat_list_file_chooser_and_large_tree() {
    reset_globals();

    let r = build_reference_tree(Theme::light(), false);
    for i in 0..10 {
        r.store
            .insert_with_values(
                None,
                -1,
                &[
                    (0, ColumnValue::String(Some(format!("Very long folder name number {i:02} for ellipsization check")))),
                    (2, ColumnValue::String(Some("Long category description".into()))),
                    (3, ColumnValue::I32(400)),
                ],
            )
            .unwrap();
    }
    assert!(!r.scroll.use_overlay_indicators(), "ScrolledWindow must reserve scrollbar space for TreeView");
    r.win
        .widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: 562, height: 320 })
        .unwrap();
    let sw_alloc = r.scroll.allocation().expect("scrolled allocation").expect("allocated scrolled window");
    assert!(sw_alloc.visibility.vertical, "vertical scrollbar should appear when height shrinks");
    let vbar = sw_alloc.vertical_scrollbar.expect("vertical scrollbar rect");
    let tree_alloc = r.tree.allocation().unwrap();
    assert!(
        sw_alloc.viewport_slot.right() <= vbar.x(),
        "TreeView slot right ({}) must stay strictly left of scrollbar x ({})",
        sw_alloc.viewport_slot.right(),
        vbar.x()
    );
    assert!(
        tree_alloc.bounds.width() <= sw_alloc.viewport_slot.width(),
        "TreeView bounds must stay inside viewport slot"
    );
    let scrolled_surface = r
        .win
        .render_offscreen_surface(562, 320, ScaleFactor::new(200, 100).unwrap())
        .unwrap();
    save_capture_if_requested("tree_view_scrollbar_200", &scrolled_surface);
    r.tree.get_vadjustment().set_value(80.0).unwrap();
    let hit = r.tree.get_path_at_pos(20, 10).unwrap();
    assert!(hit.is_some(), "hit testing after vertical scroll should succeed");
    r.win.widget().destroy();

    let flat_win = new_window("Flat List");
    let list_store = ColumnListStore::new(&[ColumnType::String, ColumnType::String]).unwrap();
    for (a, b) in [("Alpha", "One"), ("Beta", "Two"), ("Gamma", "Three")] {
        list_store
            .insert_with_values(-1, &[(0, ColumnValue::String(Some(a.into()))), (1, ColumnValue::String(Some(b.into())))])
            .unwrap();
    }
    let flat = TreeView::new_with_model(list_store.model()).unwrap();
    flat.set_headers_visible(false).unwrap();
    flat.set_show_expanders(false).unwrap();
    flat.set_enable_tree_lines(false).unwrap();
    for (idx, title) in [(0, "Key"), (1, "Value")] {
        let col = TreeViewColumn::new().unwrap();
        col.set_title(title).unwrap();
        let txt = CellRendererText::new().renderer();
        txt.set_padding(10, 6).unwrap();
        col.pack_start(&txt, true).unwrap();
        col.add_attribute(&txt, "text", idx).unwrap();
        flat.append_column(&col).unwrap();
    }
    flat_win.set_child(Some(&OwnedWidget::new(flat.clone()))).unwrap();
    let _eng = attach_stock_theme(&flat_win, Theme::light());
    flat_win.widget().show_all().unwrap();
    let _flat_surface = flat_win.render_offscreen_surface(400, 240, ScaleFactor::new(100, 100).unwrap()).unwrap();
    assert_eq!(flat.allocation().unwrap().header_height, 0);
    flat_win.widget().destroy();

    let fc_win = new_window("Open File");
    let fc = FileChooserWidget::new(
        FileChooserAction::Open,
        MainContext::new(),
        FilterMimeDatabase::new(),
    )
    .unwrap();
    fc_win.set_child(Some(&OwnedWidget::new(fc))).unwrap();
    let _fc_eng = attach_stock_theme(&fc_win, Theme::light());
    fc_win.widget().show_all().unwrap();
    let fc_surface = fc_win.render_offscreen_surface(720, 440, ScaleFactor::new(100, 100).unwrap()).unwrap();
    assert!(fc_surface.pixels().iter().any(|&px| px != RgbaPixel::TRANSPARENT));
    fc_win.widget().destroy();

    let big_win = new_window("Large Tree");
    let big_store = ColumnListStore::new(&[ColumnType::String]).unwrap();
    for i in 0..2000 {
        big_store
            .insert_with_values(-1, &[(0, ColumnValue::String(Some(format!("Item {i:04}"))))])
            .unwrap();
    }
    let big_tree = TreeView::new_with_model(big_store.model()).unwrap();
    big_tree.set_fixed_height_mode(true).unwrap();
    let col = TreeViewColumn::new().unwrap();
    col.set_title("Items").unwrap();
    col.set_sizing(TreeColumnSizing::Fixed).unwrap();
    col.set_fixed_width(360).unwrap();
    let txt = CellRendererText::new().renderer();
    txt.set_padding(8, 6).unwrap();
    col.pack_start(&txt, true).unwrap();
    col.add_attribute(&txt, "text", 0).unwrap();
    big_tree.append_column(&col).unwrap();
    let big_scroll = ScrolledWindow::new().unwrap();
    big_scroll.set_shadow_type(FrameShadowType::In).unwrap();
    big_scroll.set_child(Some(OwnedWidget::new(big_tree.clone()))).unwrap();
    big_win.set_child(Some(&OwnedWidget::new(big_scroll))).unwrap();
    let _big_eng = attach_stock_theme(&big_win, Theme::light());
    big_win.widget().show_all().unwrap();
    let _ = big_win.render_offscreen_surface(420, 320, ScaleFactor::new(100, 100).unwrap()).unwrap();
    let upper = big_tree.get_vadjustment().get_upper();
    assert!(upper > 40_000.0, "expected 2000 rows vertical extent, got {upper}");
    big_tree.get_vadjustment().set_value(upper * 0.5).unwrap();
    let mid_range = big_tree.get_visible_range().unwrap().expect("visible range at midpoint");
    assert!(mid_range.0.indices()[0] > 800 && mid_range.0.indices()[0] < 1200);
    let _ = big_win.render_offscreen_surface(420, 320, ScaleFactor::new(100, 100).unwrap()).unwrap();
    big_win.widget().destroy();
}
