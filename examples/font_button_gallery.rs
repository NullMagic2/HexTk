//! Render two native font specimens in the Classic light and dark themes.
use hex_toolkit::{
    FontButton, OwnedWidget, RgbProfile, Window,
    box_layout::BoxOrientation,
    gdk_desktop::{GdkDisplay, GdkScreen},
    label_decoration::SectionHeading,
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    system_fonts::default_font_map,
    theme::{StyleEngine, Theme, set_theme},
    widget_box::WidgetBox,
};
use std::path::PathBuf;
type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn bind(obj: OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result {
    obj.widget_state().get_style_context()?.set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(child, screen, env)?;
    }
    Ok(())
}
fn main() -> Result {
    let out = PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(|| "target/font-button".into()));
    std::fs::create_dir_all(&out)?;
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    let map = default_font_map();
    for (mode, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let win = Window::new();
        win.set_title(Some("Font preferences"))?;
        win.install_base_header_bar(Some("Font preferences"), true)?;
        let panel = WidgetBox::new(BoxOrientation::Vertical, 10);
        let body = panel.widget();
        body.set_margin_start(20);
        body.set_margin_end(20);
        body.set_margin_top(16);
        body.set_margin_bottom(16);
        for (title, name) in [("Body text", "Noto Serif Italic 8"), ("Headings", "Ubuntu Bold 14")] {
            let font = FontButton::new(map.clone())?;
            font.set_font_name(name)?;
            panel.add(OwnedWidget::new(SectionHeading::new(title)))?;
            panel.add(OwnedWidget::new(font))?;
        }
        win.set_child(Some(&OwnedWidget::new(panel)))?;
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        let _binding = engine.bind_screen(&env, &screen);
        bind(OwnedWidget::new(win.clone()), &screen, &env)?;
        win.widget().show_all()?;
        for n in [1, 2] {
            let surface = win.render_offscreen_surface(396, 336, ScaleFactor::new(n, 1)?)?;
            let png = encode_png_rgba(
                surface.dimensions(),
                surface.pixels(),
                RgbProfile::Srgb,
                PngEncodeOptions::default(),
            )?;
            std::fs::write(out.join(format!("font_button_{mode}_{n}x.png")), png.bytes())?;
        }
        win.widget().destroy();
    }
    Ok(())
}
