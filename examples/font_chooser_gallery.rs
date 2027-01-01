//! Render the public FontChooserDialog with a short filter over the installed fonts.
use hex_toolkit::color::RgbProfile;
use hex_toolkit::font_chooser::{
    FontChooserDialog, FontChooserProperty, FontChooserValue, FontChooserWidget,
};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::system_fonts::default_font_map;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant, set_theme};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{
    Window, box_layout::BoxOrientation, frame::FrameShadowType, label_decoration::SectionHeading,
    widget::Label, widget_box::WidgetBox,
};
use std::path::PathBuf;
use std::rc::Rc;

fn bind(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) {
    if let Ok(ctx) = obj.widget_state().get_style_context() {
        ctx.set_screen(Some(screen), Some(env));
    }
    if let Ok(children) = obj.all_children() {
        for child in children {
            bind(&child, screen, env);
        }
    }
}
// Show both orientations using real lists and an overflowing text viewport.
fn preview_window() -> Result<Window, Box<dyn std::error::Error>> {
    let win = Window::new();
    win.set_title(Some("Font preview"))?;
    win.install_base_header_bar(Some("Font preview"), true)?;
    win.set_default_size(664, 469);
    let content = WidgetBox::new(BoxOrientation::Vertical, 12);
    let body = content.widget();
    body.set_margin_start(16);
    body.set_margin_end(16);
    body.set_margin_top(16);
    body.set_margin_bottom(16);
    let chooser = FontChooserWidget::new(default_font_map())?;
    chooser.set_property(
        FontChooserProperty::ShowPreviewEntry,
        FontChooserValue::Boolean(false),
    )?;
    for w in [
        chooser.search_entry().widget(),
        chooser.size_input().widget(),
    ] {
        w.set_no_show_all(true)?;
        w.hide()?;
    }
    chooser.set_filter_func(Some(Rc::new(|family, _| {
        matches!(
            family.name(),
            "Cantarell"
                | "DejaVu Sans"
                | "DejaVu Serif"
                | "DejaVu Sans Mono"
                | "Liberation Mono"
                | "Liberation Sans"
                | "Liberation Serif"
                | "Noto Sans"
                | "Noto Serif"
                | "Ubuntu"
                | "Ubuntu Mono"
        )
    })))?;
    chooser.set_font("Noto Serif 16")?;
    let text = Label::new(
        "The quick brown fox jumps over the lazy dog.   0123456789   ·   ÁÉÍÓÚ   Çã   Ωμέγα",
    );
    text.set_attributes(chooser.preview_entry().get_attributes().as_ref())?;
    text.widget().set_margin_start(14);
    text.widget().set_margin_end(14);
    let scroll = ScrolledWindow::new()?;
    scroll.set_policies(ScrolledWindowPolicies {
        horizontal: ScrolledWindowPolicy::Automatic,
        vertical: ScrolledWindowPolicy::Never,
    })?;
    scroll.set_overlay_scrolling(false)?;
    scroll.set_shadow_type(FrameShadowType::In)?;
    scroll
        .widget()
        .get_style_context()?
        .add_class("rounded-list")?;
    scroll.widget().set_size_request(-1, 108);
    scroll.add_with_viewport(OwnedWidget::new(text))?;
    content.pack_start(OwnedWidget::new(chooser), true, true, 0)?;
    content.pack_start(
        OwnedWidget::new(SectionHeading::new("Preview")),
        false,
        true,
        0,
    )?;
    content.pack_start(OwnedWidget::new(scroll), false, true, 0)?;
    win.set_child(Some(&OwnedWidget::new(content)))?;
    Ok(win)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/font-chooser".into()),
    );
    std::fs::create_dir_all(&dir)?;
    let n = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "1".into())
        .parse::<u32>()?;
    let scale = ScaleFactor::new(n, 1)?;
    for variant in [ThemeVariant::Light, ThemeVariant::Dark] {
        let theme = Theme::for_variant(variant);
        set_theme(theme.clone());
        // Keep the owning dialog alive until the window has been rendered.
        let dlg;
        let (name, win) = if std::env::args().any(|arg| arg == "--scrollbars") {
            ("Scrollbar", preview_window()?)
        } else {
            dlg = FontChooserDialog::new(None, None, default_font_map())?;
            dlg.set_filter_func(Some(Rc::new(|family, _| {
                matches!(
                    family.name(),
                    "DejaVu Sans"
                        | "Liberation Sans"
                        | "Noto Sans"
                        | "Noto Serif"
                        | "Ubuntu"
                        | "Ubuntu Mono"
                )
            })))?;
            dlg.set_font("Noto Serif 16")?;
            ("FontChooser", dlg.window())
        };
        let display = GdkDisplay::new(":99")?;
        let screen = GdkScreen::new(&display, 0, ":99.0")?;
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        let _binding = engine.bind_screen(&env, &screen);
        bind(&OwnedWidget::new(win.clone()), &screen, &env);
        win.widget().show_all()?;
        let size = win.default_size();
        let surface = win.render_offscreen_surface(size.width as u32, size.height as u32, scale)?;
        let png = encode_png_rgba(
            surface.dimensions(),
            surface.pixels(),
            RgbProfile::Srgb,
            PngEncodeOptions::default(),
        )?;
        let mode = if variant.is_dark() { "Dark" } else { "Light" };
        std::fs::write(dir.join(format!("{name}-{mode}-{n}x.png")), png.bytes())?;
        win.widget().destroy();
    }
    Ok(())
}
