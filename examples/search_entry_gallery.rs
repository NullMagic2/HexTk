//! Native HexTk demonstration for Classic SearchEntry using the stock themed widget
//! without any preview CSS or manual demo SVG icons.
//!
//! Capture headless PNGs:
//!   cargo run --example search_entry_gallery -- --capture-dir /tmp/hextk_search

#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::label_decoration::{LabelDecoration, SectionHeading};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::search_entry::SearchEntry;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant, set_theme};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::path::{Path, PathBuf};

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

fn build_stock_search_window(theme: Theme) -> Result<(Window, SearchEntry, StyleEngine), Box<dyn std::error::Error>> {
    set_theme(theme.clone());
    let win = Window::new();
    win.set_title(Some("SearchEntry"))?;
    let bar = win.install_base_header_bar(Some("SearchEntry"), true)?;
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

    let body = WidgetBox::new(BoxOrientation::Vertical, 18);
    body.widget().set_margin_top(20);
    body.widget().set_margin_bottom(20);
    body.widget().set_margin_start(32);
    body.widget().set_margin_end(32);

    let mut focused_entry = None;
    for (idx, heading_text) in ["Default", "Focused", "Disabled"].iter().enumerate() {
        let group = WidgetBox::new(BoxOrientation::Vertical, 8);
        let heading = SectionHeading::new(*heading_text);
        heading.set_decoration(LabelDecoration::None);
        group.pack_start(OwnedWidget::new(heading), false, false, 0)?;

        let start = std::time::Instant::now();
        let search = SearchEntry::new(move || start.elapsed().as_nanos() as u64)?;
        search.entry().set_placeholder_text(Some("Search files and folders"))?;
        if idx == 1 {
            search.entry().set_text("Meeting notes")?;
            focused_entry = Some(search.clone());
        }
        if idx == 2 {
            search.widget().set_sensitive(false)?;
        }
        group.pack_start(OwnedWidget::new(search), false, true, 0)?;
        body.pack_start(OwnedWidget::new(group), false, true, 0)?;
    }

    win.set_child(Some(&OwnedWidget::new(body)))?;
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    Ok((win, focused_entry.unwrap(), engine))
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
    let dir = capture_dir.unwrap_or_else(|| PathBuf::from("/tmp/hextk_search_entry_gallery"));
    for (slug, variant, scale) in [
        ("search_entry_light_100", ThemeVariant::Light, ScaleFactor::new(1, 1)?),
        ("search_entry_light_150", ThemeVariant::Light, ScaleFactor::new(3, 2)?),
        ("search_entry_light_200", ThemeVariant::Light, ScaleFactor::new(2, 1)?),
        ("search_entry_dark_200", ThemeVariant::Dark, ScaleFactor::new(2, 1)?),
    ] {
        let (win, focused, _engine) = build_stock_search_window(Theme::for_variant(variant))?;
        win.set_default_size(562, 366);
        win.widget().show_all()?;
        focused.entry().grab_focus_without_selecting()?;
        focused.entry().editable().set_position(None);
        let mut ev = GdkEvent::new(GdkEventType::FocusChange);
        ev.set_payload(GdkEventPayload::Focus { in_: true })?;
        let _ = focused.widget().send_focus_change(&ev, true);
        let surface = win.render_offscreen_surface(562, 366, scale)?;
        save_png(&dir.join(format!("{slug}.png")), &surface)?;
        win.widget().destroy();
    }
    println!("Captured stock SearchEntry galleries to {}", dir.display());
    Ok(())
}
