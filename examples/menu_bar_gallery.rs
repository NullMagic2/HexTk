//! Native HexTk Classic MenuBar and cascading menu demonstration ("Document editor").
//! Demonstrates the reusable MenuBar strip, active heading rim, aligned icons and shortcuts,
//! submenu arrow suppression while mapped, 6 px cascading overlap, first-row vertical
//! alignment, and edge-flip placement in Classic Light and Classic Dark.

#![deny(unsafe_code)]

use hex_toolkit::accelerator::{ACCEL_CONTROL, ACCEL_SHIFT, AcceleratorGroup, AcceleratorKey, AcceleratorPolicy};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::image::Image;
use hex_toolkit::keysym::keyval_from_name;
use hex_toolkit::menu::{
    DEFAULT_MENU_SUBMENU_OVERLAP, ImageMenuItem, Menu, MenuBar, MenuEnvironment, MenuItem,
    SeparatorMenuItem,
};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::{Scrollbar, SearchBar};
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::svg::SvgDocument;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant, set_theme};
use hex_toolkit::widget::{Label, WidgetDrawContext};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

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

fn symbolic_svg(path_body: &str, dark: bool) -> Image {
    let stroke = if dark { "#E6EBF5" } else { "#202630" };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" width="18" height="18" fill="none" stroke="{stroke}" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round">{path_body}</svg>"#
    );
    let doc = SvgDocument::parse(svg.as_bytes()).expect("parse symbolic svg");
    let pixels = doc.render(32, 32, None).expect("render svg");
    Image::new_from_scaled_pixels(Arc::new(pixels), PixelDimensions::new(16, 16).unwrap()).expect("scaled image")
}

fn icon_doc(dark: bool) -> Image {
    symbolic_svg(r#"<path d="M4.2 2.2h6.2l3.4 3.4v10.2H4.2z"/><path d="M10.2 2.2v3.6h3.6"/>"#, dark)
}
fn icon_folder(dark: bool) -> Image {
    symbolic_svg(r#"<path d="M2.2 4.4h4.4l1.6 1.8h7.6v8.6H2.2z"/>"#, dark)
}
fn icon_clock(dark: bool) -> Image {
    symbolic_svg(r#"<circle cx="9" cy="9" r="6.6"/><path d="M9 5.2v4l2.7 1.8"/>"#, dark)
}
fn icon_save(dark: bool) -> Image {
    symbolic_svg(r#"<path d="M3 2.5h9.6l2.4 2.4V15.5H3z"/><path d="M5.5 2.5v4.3h6.2V2.5"/><rect x="5.4" y="10.2" width="7.2" height="5.3"/>"#, dark)
}
fn icon_save_as(dark: bool) -> Image {
    symbolic_svg(r#"<path d="M2.8 2.6h8.6l2.2 2.2v3.6M2.8 2.6v12.6h5.6"/><path d="M5.2 2.6v3.8h5V2.6"/><path d="M10.2 14.8l4.9-4.9 1.6 1.6-4.9 4.9-2.2.6z"/>"#, dark)
}
fn icon_print(dark: bool) -> Image {
    symbolic_svg(r#"<path d="M5 6.4V2.8h8v3.6"/><rect x="2.4" y="6.4" width="13.2" height="5.8" rx="1.2"/><path d="M5 10.6h8v4.8H5z"/>"#, dark)
}
fn icon_close(dark: bool) -> Image {
    symbolic_svg(r#"<path d="M4.5 4.5l9 9M13.5 4.5l-9 9"/>"#, dark)
}
fn icon_eraser(dark: bool) -> Image {
    symbolic_svg(r#"<path d="M3.2 12.2l6.4-6.4 4.8 4.8-3.8 3.8H6.0z"/><path d="M7.0 8.4l4.8 4.8M10.6 14.4h4.4"/>"#, dark)
}

fn make_image_item(
    env: &MenuEnvironment,
    label: &str,
    icon: Image,
    accel: Option<(&str, &str, u32)>,
) -> MenuItem {
    let im = ImageMenuItem::new_with_label(label).expect("image menu item");
    im.set_always_show_image(true).expect("always show image");
    im.set_image(Some(&icon)).expect("set image");
    let item = im.item();
    if let Some((path, key_name, mods)) = accel {
        let _ = env.accelerator_map().add_entry(path, AcceleratorKey { keyval: keyval_from_name(key_name), modifiers: mods });
        let _ = item.set_accel_path(Some(path));
    }
    item
}

struct EditorDemo {
    win: Window,
    bar: MenuBar,
    file_heading: MenuItem,
    file_menu: Menu,
    open_item: MenuItem,
    save_as_item: MenuItem,
    recent_item: MenuItem,
    recent_menu: Menu,
    first_recent: MenuItem,
    _engine: StyleEngine,
    screen: GdkScreen,
    env: StyleEnvironment,
}

fn build_editor_demo(variant: ThemeVariant) -> EditorDemo {
    let theme = Theme::for_variant(variant);
    let dark = variant.is_dark();
    set_theme(theme.clone());
    set_effect_settings(EffectSettings::full());

    let win = Window::new();
    win.set_title(Some("Document editor")).expect("title");
    let hb = win.install_base_header_bar(Some("Document editor"), true).expect("header bar");
    hb.synchronize_window_controls(
        HeaderBarDecorationContext {
            is_toplevel: true,
            sovereign: true,
            resizable: true,
            deletable: true,
            maximized: false,
            window_icon_available: false,
            application_menu_available: false,
            shell_shows_application_menu: false,
        },
        None,
    )
    .expect("controls");
    win.set_default_size(640, 420);

    let accel_group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    win.add_accel_group(&accel_group).expect("add accel group");
    let menu_env = MenuEnvironment::default();

    let bar = MenuBar::new(&menu_env);
    let file_heading = MenuItem::new_with_mnemonic("_File").expect("file");
    let edit_heading = MenuItem::new_with_mnemonic("_Edit").expect("edit");
    let view_heading = MenuItem::new_with_mnemonic("_View").expect("view");
    let help_heading = MenuItem::new_with_mnemonic("_Help").expect("help");

    let file_menu = Menu::new(&menu_env).expect("file menu");
    file_menu.set_accel_group(Some(accel_group)).expect("file accel group");

    let recent_menu = Menu::new(&menu_env).expect("recent menu");
    let recent_docs = Rc::new(RefCell::new(vec![
        "Draft 03.txt".to_owned(),
        "Meeting notes.odt".to_owned(),
        "Project brief.pdf".to_owned(),
    ]));
    let first_recent = make_image_item(&menu_env, "Draft 03.txt", icon_doc(dark), None);
    let second_recent = make_image_item(&menu_env, "Meeting notes.odt", icon_doc(dark), None);
    let third_recent = make_image_item(&menu_env, "Project brief.pdf", icon_doc(dark), None);
    let clear_recent = make_image_item(&menu_env, "Clear recent files", icon_eraser(dark), None);
    recent_menu.shell().append(&first_recent).expect("append recent 1");
    recent_menu.shell().append(&second_recent).expect("append recent 2");
    recent_menu.shell().append(&third_recent).expect("append recent 3");
    recent_menu.shell().append(&SeparatorMenuItem::new().expect("sep").menu_item()).expect("append recent sep");
    recent_menu.shell().append(&clear_recent).expect("append clear");

    let new_item = make_image_item(&menu_env, "New", icon_doc(dark), Some(("<Editor>/File/New", "n", ACCEL_CONTROL)));
    let open_item = make_image_item(&menu_env, "Open…", icon_folder(dark), Some(("<Editor>/File/Open", "o", ACCEL_CONTROL)));
    let recent_item = make_image_item(&menu_env, "Recent files", icon_clock(dark), None);
    recent_item.set_submenu(Some(&recent_menu)).expect("set recent submenu");
    let save_item = make_image_item(&menu_env, "Save", icon_save(dark), Some(("<Editor>/File/Save", "s", ACCEL_CONTROL)));
    let save_as_item = make_image_item(&menu_env, "Save As…", icon_save_as(dark), Some(("<Editor>/File/SaveAs", "s", ACCEL_CONTROL | ACCEL_SHIFT)));
    let print_item = make_image_item(&menu_env, "Print…", icon_print(dark), Some(("<Editor>/File/Print", "p", ACCEL_CONTROL)));
    let close_item = make_image_item(&menu_env, "Close", icon_close(dark), Some(("<Editor>/File/Close", "w", ACCEL_CONTROL)));

    let docs_ref = recent_docs.clone();
    let recent_parent_ref = recent_item.clone();
    clear_recent.connect_activate(move |_| {
        docs_ref.borrow_mut().clear();
        let _ = recent_parent_ref.widget().set_sensitive(false);
    });

    file_menu.shell().append(&new_item).expect("new");
    file_menu.shell().append(&open_item).expect("open");
    file_menu.shell().append(&recent_item).expect("recent");
    file_menu.shell().append(&SeparatorMenuItem::new().expect("sep").menu_item()).expect("sep1");
    file_menu.shell().append(&save_item).expect("save");
    file_menu.shell().append(&save_as_item).expect("save_as");
    file_menu.shell().append(&SeparatorMenuItem::new().expect("sep").menu_item()).expect("sep2");
    file_menu.shell().append(&print_item).expect("print");
    file_menu.shell().append(&SeparatorMenuItem::new().expect("sep").menu_item()).expect("sep3");
    file_menu.shell().append(&close_item).expect("close");
    file_heading.set_submenu(Some(&file_menu)).expect("set file submenu");

    for (heading, entries) in [
        (&edit_heading, &["Undo", "Redo", "Cut", "Copy", "Paste"][..]),
        (&view_heading, &["Zoom In", "Zoom Out", "Word Wrap"][..]),
        (&help_heading, &["Keyboard Shortcuts", "About Document editor"][..]),
    ] {
        let m = Menu::new(&menu_env).expect("sibling menu");
        for title in entries {
            m.shell().append(&MenuItem::new_with_label(title).expect("item")).expect("append");
        }
        heading.set_submenu(Some(&m)).expect("set submenu");
    }

    for h in [&file_heading, &edit_heading, &view_heading, &help_heading] {
        bar.shell().append(h).expect("append heading");
    }

    let root = WidgetBox::new(BoxOrientation::Vertical, 0);
    bar.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("bar hexpand");
    bar.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    root.pack_start(OwnedWidget::new(bar.clone()), false, false, 0).expect("pack bar");

    // Local to this example: remove standalone search close × beside Draft.
    let search_bar = SearchBar::new().expect("search bar");
    search_bar.set_show_close_button(false).expect("hide search close");
    let draft_entry = Entry::new("Draft 03").expect("draft entry");
    search_bar.connect_entry(Some(&draft_entry)).expect("connect entry");
    search_bar.set_search_mode(false).expect("search hidden");

    let doc_body = WidgetBox::new(BoxOrientation::Vertical, 12);
    doc_body.widget().set_margin_top(26);
    doc_body.widget().set_margin_bottom(14);
    doc_body.widget().set_margin_start(28);
    doc_body.widget().set_margin_end(28);
    doc_body.widget().set_expand(WidgetLayoutAxis::Vertical, true).expect("body vexpand");
    doc_body.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Fill);

    let doc_title = Label::new("Draft 03");
    doc_title.set_xalign(0.0);
    let doc_text = Label::new("A short guide to keyboard shortcuts.\nPress Ctrl and F to search this document.");
    doc_text.set_xalign(0.0);
    doc_body.pack_start(OwnedWidget::new(doc_title), false, false, 0).expect("pack title");
    doc_body.pack_start(OwnedWidget::new(doc_text), false, false, 0).expect("pack text");
    root.pack_start(OwnedWidget::new(doc_body), true, true, 0).expect("pack body");

    let hscroll = Scrollbar::new(BoxOrientation::Horizontal, None).expect("hscroll");
    hscroll.widget().set_margin_start(14);
    hscroll.widget().set_margin_end(14);
    hscroll.widget().set_margin_bottom(8);
    root.pack_start(OwnedWidget::new(hscroll), false, false, 0).expect("pack scroll");

    win.set_child(Some(&OwnedWidget::new(root))).expect("set child");

    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    bind_subtree(&OwnedWidget::new(file_menu.clone()), &screen, &env);
    bind_subtree(&OwnedWidget::new(recent_menu.clone()), &screen, &env);
    win.widget().show_all().expect("show win");
    file_menu.widget().show_all().expect("show file");
    recent_menu.widget().show_all().expect("show recent");

    EditorDemo {
        win, bar, file_heading, file_menu, open_item, save_as_item, recent_item, recent_menu, first_recent,
        _engine: engine, screen, env,
    }
}

fn map_subtree(obj: &OwnedWidget) {
    let _ = obj.widget_state().set_mapped(true);
    if let Ok(children) = obj.all_children() {
        for child in children {
            map_subtree(&child);
        }
    }
}

fn draw_popup_with_shadow(
    surface: &Rc<RefCell<CpuSurface>>,
    menu: &Menu,
    x: i32,
    y: i32,
    scale: ScaleFactor,
    dark: bool,
) -> GdkRectangle {
    let (_, nat) = menu.widget().get_preferred_size().expect("menu preferred size");
    let w = nat.width.max(120);
    let h = nat.height.max(40);
    menu.allocate(GdkRectangle { x: 0, y: 0, width: w, height: h }, -1).expect("alloc menu");
    if let Some(t) = menu.toplevel() {
        let _ = t.widget().show_all();
        let _ = t.widget().set_mapped(true);
    }
    map_subtree(&OwnedWidget::new(menu.clone()));

    // Subtle soft drop shadow beneath popup frame (outside visible frame, respecting corners).
    let surf_dims = surface.borrow().dimensions();
    let full_logical = PixelRect::new(0, 0, 640, 420).unwrap();
    let base_ctx = WidgetDrawContext::new(surface.clone(), full_logical).with_scale(scale).expect("scale");
    let shadow_alpha = if dark { 52 } else { 22 };
    for (expand, dy, a) in [(3_i64, 3_i64, shadow_alpha / 2), (1_i64, 2_i64, shadow_alpha)] {
        if let Ok(sr) = PixelRect::new(i64::from(x) - expand, i64::from(y) + dy - expand / 2, (w as i64 + expand * 2).max(1) as u32, (h as i64 + expand * 2).max(1) as u32) {
            let _ = base_ctx.fill_rounded_box(sr, 9.0, RgbaPixel::new(10, 18, 32, a), 0, RgbaPixel::TRANSPARENT);
        }
    }

    let phys_w = scale.snap_edge(i64::from(w)).unwrap_or(i64::from(w)).max(1) as u32;
    let phys_h = scale.snap_edge(i64::from(h)).unwrap_or(i64::from(h)).max(1) as u32;
    let phys_x = scale.snap_edge(i64::from(x)).unwrap_or(i64::from(x));
    let phys_y = scale.snap_edge(i64::from(y)).unwrap_or(i64::from(y));
    let popup_dims = hex_toolkit::geometry::PixelDimensions::new(phys_w, phys_h).unwrap();
    let popup_surf = Rc::new(RefCell::new(CpuSurface::new(popup_dims, RgbaPixel::TRANSPARENT).unwrap()));
    let menu_ctx = WidgetDrawContext::new(
        popup_surf.clone(),
        PixelRect::new(0, 0, w as u32, h as u32).unwrap(),
    )
    .with_scale(scale)
    .expect("menu scale")
    .with_direct_surface(true);
    let _ = surf_dims;
    let _ = menu.widget().draw_checked(&menu_ctx);
    let popup_borrowed = popup_surf.borrow();
    let _ = surface.borrow_mut().blit(&popup_borrowed, popup_borrowed.dimensions().bounds(), phys_x, phys_y);
    GdkRectangle { x, y, width: w, height: h }
}

fn save_png(surface: &CpuSurface, path: &Path) {
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(path, png.bytes()).expect("write png");
}

#[derive(Clone, Copy)]
enum CaptureState { Closed, FileOpen, Expanded, EdgeFlip, Shortcuts(hex_toolkit::AcceleratorLabelStyle) }

fn capture_scene(dir: &Path, name: &str, variant: ThemeVariant, scale: ScaleFactor, state: CaptureState) {
    let demo = build_editor_demo(variant);
    let dark = variant.is_dark();

    // Sync selection state before base window render so File tab shows open heading when appropriate.
    match state {
        CaptureState::Closed => {
            let _ = demo.file_menu.widget().set_visible(false);
            let _ = demo.recent_menu.widget().set_visible(false);
        }
        CaptureState::Shortcuts(style) => {
            for item in demo.file_menu.shell().items() {
                if let Some(label) = item.accelerator_label() {
                    label.set_style(style).expect("shortcut presentation");
                }
            }
            // Offscreen capture draws the popup explicitly without a native window.
            let _ = demo.bar.shell().select_item(&demo.file_heading);
            demo.file_menu.shell().select_item(&demo.save_as_item).expect("select Save As");
            demo.recent_menu.widget().set_visible(false).expect("hide Recent files");
        }
        CaptureState::FileOpen => {
            let _ = demo.bar.shell().select_item(&demo.file_heading);
            let _ = demo.file_menu.shell().select_item(&demo.open_item);
            let _ = demo.recent_menu.widget().set_visible(false);
            let _ = demo.recent_menu.widget().set_mapped(false);
        }
        CaptureState::Expanded | CaptureState::EdgeFlip => {
            let _ = demo.bar.shell().select_item(&demo.file_heading);
            let _ = demo.file_menu.shell().select_item(&demo.recent_item);
            let _ = demo.recent_menu.widget().set_visible(true);
            let _ = demo.recent_menu.widget().set_mapped(true);
            let _ = demo.recent_menu.shell().select_item(&demo.first_recent);
        }
    }

    let base_surface = demo.win.render_offscreen_surface(640, 420, scale).expect("render base");
    let shared = Rc::new(RefCell::new(base_surface));
    let _ = (&demo.screen, &demo.env);

    if !matches!(state, CaptureState::Closed) {
        let fh = demo.file_heading.widget().allocation();
        let bar_a = demo.bar.widget().allocation();
        let (_, f_nat) = demo.file_menu.widget().get_preferred_size().expect("file menu size");
        let parent_x = match state {
            CaptureState::EdgeFlip => (640 - f_nat.width.max(120) - 14).max(12),
            _ => fh.x.max(12),
        };
        let parent_y = bar_a.y + bar_a.height - 1;
        let parent_rect = draw_popup_with_shadow(&shared, &demo.file_menu, parent_x, parent_y, scale, dark);

        if matches!(state, CaptureState::Expanded | CaptureState::EdgeFlip) {
            let recent_a = demo.recent_item.widget().allocation();
            let (_, r_nat) = demo.recent_menu.widget().get_preferred_size().expect("recent size");
            let r_w = r_nat.width.max(120);
            let r_h = r_nat.height.max(40);
            let _ = demo.recent_menu.allocate(GdkRectangle { x: 0, y: 0, width: r_w, height: r_h }, -1);
            let first_a = demo.first_recent.widget().allocation();
            // Align first child row vertical center directly onto Recent files vertical center.
            let parent_row_center_y = parent_rect.y + recent_a.y + recent_a.height / 2;
            let child_row_center_offset = first_a.y + first_a.height / 2;
            let child_y = parent_row_center_y - child_row_center_offset;
            let overlap = DEFAULT_MENU_SUBMENU_OVERLAP;
            let child_x = match state {
                CaptureState::EdgeFlip => parent_rect.x - r_w + overlap,
                _ => parent_rect.x + parent_rect.width - overlap,
            };
            draw_popup_with_shadow(&shared, &demo.recent_menu, child_x, child_y, scale, dark);
        }
    }

    let final_surf = shared.borrow();
    let out = dir.join(name);
    save_png(&final_surf, &out);
    println!("Wrote {} ({}x{})", out.display(), final_surf.dimensions().width(), final_surf.dimensions().height());
}

fn capture_shortcuts(dir: &Path, name: &str, variant: ThemeVariant, style: hex_toolkit::AcceleratorLabelStyle) {
    use hex_toolkit::{SectionHeading, accelerator::ShortcutsShortcut};
    let theme = Theme::for_variant(variant);
    set_theme(theme.clone());
    let win = Window::new();
    let title = "Keyboard shortcuts";
    win.set_title(Some(title)).unwrap();
    win.set_resizable(false);
    let bar = win.install_base_header_bar(Some(title), true).unwrap();
    bar.synchronize_window_controls(HeaderBarDecorationContext {
        is_toplevel: true, sovereign: false, resizable: false, deletable: true,
        maximized: false, window_icon_available: false, application_menu_available: false,
        shell_shows_application_menu: false,
    }, Some(":close")).unwrap();
    let panel = WidgetBox::new(BoxOrientation::Vertical, 12);
    panel.widget().set_margin_start(24);
    panel.widget().set_margin_end(24);
    panel.widget().set_margin_top(16);
    panel.widget().set_margin_bottom(16);
    let entries = [
        ("<Control>c", "Copy"),
        ("<Control><Shift>s", "Save as"),
        ("<Control>z", "Undo"),
        ("F3 <Control>g", "Find next"),
        ("<Alt>1...9", "Switch tab"),
    ];
    for (i, (binding, command)) in entries.into_iter().enumerate() {
        if i == 0 || i == 3 {
            let heading = SectionHeading::new(if i == 0 { "Editing" } else { "Navigation" });
            if i != 0 { heading.widget().set_margin_top(6); }
            panel.add(OwnedWidget::new(heading)).unwrap();
        }
        let row = ShortcutsShortcut::new(Some(binding), command, AcceleratorPolicy::default()).unwrap();
        row.body().set_spacing(28);
        let keys = row.shortcut_label();
        keys.set_style(style).unwrap();
        keys.widget().set_size_request(184, 24);
        panel.add(OwnedWidget::new(row)).unwrap();
    }
    win.set_child(Some(&OwnedWidget::new(panel))).unwrap();
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    win.widget().show_all().unwrap();
    for n in [1, 2] {
        let surface = win.render_offscreen_surface(396, 334, ScaleFactor::new(n, 1).unwrap()).unwrap();
        save_png(&surface, &dir.join(format!("{name}-{n}x.png")));
    }
}

#[path = "common/field_notes.rs"]
mod field_notes;
#[path = "menu_bar_gallery/application_window.rs"]
mod application_window;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--application-window") {
        application_window::capture(Path::new(&args[2])).expect("ApplicationWindow captures");
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--accelerators" || a == "--shortcuts") {
        use hex_toolkit::AcceleratorLabelStyle::{AccentKey, Segmented};
        let dir = PathBuf::from(args.get(pos + 1).expect("capture dir"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        for (id, style) in [("segmented", Segmented), ("accent", AccentKey)] {
            for (variant, name) in [(ThemeVariant::Light, "light"), (ThemeVariant::Dark, "dark")] {
                if args[pos] == "--shortcuts" {
                    capture_shortcuts(&dir, &format!("{id}-{name}"), variant, style);
                    continue;
                }
                for scale in [1, 2] {
                    let file = format!("{id}-{name}-{scale}x.png");
                    capture_scene(&dir, &file, variant, ScaleFactor::new(scale, 1).unwrap(), CaptureState::Shortcuts(style));
                }
            }
        }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--capture") {
        let dir = PathBuf::from(args.get(pos + 1).expect("capture dir"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let s1 = ScaleFactor::new(1, 1).unwrap();
        let s2 = ScaleFactor::new(2, 1).unwrap();
        capture_scene(&dir, "menubar_closed_light_1x.png", ThemeVariant::Light, s1, CaptureState::Closed);
        capture_scene(&dir, "menubar_closed_light_2x.png", ThemeVariant::Light, s2, CaptureState::Closed);
        capture_scene(&dir, "menubar_closed_dark_1x.png", ThemeVariant::Dark, s1, CaptureState::Closed);
        capture_scene(&dir, "menubar_closed_dark_2x.png", ThemeVariant::Dark, s2, CaptureState::Closed);
        capture_scene(&dir, "menubar_open_light_1x.png", ThemeVariant::Light, s1, CaptureState::FileOpen);
        capture_scene(&dir, "menubar_open_light_2x.png", ThemeVariant::Light, s2, CaptureState::FileOpen);
        capture_scene(&dir, "menubar_open_dark_1x.png", ThemeVariant::Dark, s1, CaptureState::FileOpen);
        capture_scene(&dir, "menubar_open_dark_2x.png", ThemeVariant::Dark, s2, CaptureState::FileOpen);
        capture_scene(&dir, "menubar_expanded_light_1x.png", ThemeVariant::Light, s1, CaptureState::Expanded);
        capture_scene(&dir, "menubar_expanded_light_2x.png", ThemeVariant::Light, s2, CaptureState::Expanded);
        capture_scene(&dir, "menubar_expanded_dark_1x.png", ThemeVariant::Dark, s1, CaptureState::Expanded);
        capture_scene(&dir, "menubar_expanded_dark_2x.png", ThemeVariant::Dark, s2, CaptureState::Expanded);
        capture_scene(&dir, "menubar_edge_flip_light_2x.png", ThemeVariant::Light, s2, CaptureState::EdgeFlip);
        return;
    }
    let dir = std::env::temp_dir().join("hextk-menubar-gallery");
    std::fs::create_dir_all(&dir).expect("mkdir");
    capture_scene(&dir, "menubar_expanded_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), CaptureState::Expanded);
}
