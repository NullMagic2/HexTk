//! Capture the calendar and Reminder frame in the same Classic window as the
//! empty reference. Run with --capture-dir DIR to produce 1× and 2× PNGs.
use hex_toolkit::box_layout::BoxOrientation::{Horizontal, Vertical};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::frame::Frame;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::theme::{StyleEngine, Theme, set_theme};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::{Calendar, ColorButton, Expander, ExpanderSlot};
use std::path::PathBuf;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn event_body() -> Result<WidgetBox> {
    // Leave all the space between controls transparent for the window painter.
    let body = WidgetBox::new(Horizontal, 20);
    body.widget().set_margin_start(20);
    body.widget().set_margin_end(20);
    body.widget().set_margin_top(20);
    body.widget().set_margin_bottom(20);
    let calendar = Calendar::new()?;
    calendar.select_month(11, 2026)?;
    calendar.select_day(23)?;
    calendar.mark_day(8)?;
    body.pack_start(OwnedWidget::new(calendar), true, true, 0)?;

    let side = WidgetBox::new(Vertical, 20);
    side.widget().set_size_request(198, -1);
    let reminder = Frame::new(Some("Reminder"))?;
    reminder.set_content(Some(OwnedWidget::new(Label::new("10 minutes before"))))?;
    reminder.widget().set_size_request(-1, 88);
    side.pack_start(OwnedWidget::new(reminder), false, true, 0)?;

    let color_line = WidgetBox::new(Horizontal, 12);
    let caption = Label::new("Event color");
    caption.set_xalign(0.0);
    color_line.pack_start(OwnedWidget::new(caption), true, true, 0)?;
    let color = ColorButton::new()?;
    color.widget().set_size_request(76, 38);
    color_line.pack_end(OwnedWidget::new(color), false, true, 0)?;
    side.pack_start(OwnedWidget::new(color_line), false, true, 0)?;

    let details = Expander::new(Some("Details"))?;
    details.set_child(
        ExpanderSlot::Content,
        Some(OwnedWidget::new(Label::new("No guests"))),
    )?;
    details.set_expanded(true)?;
    side.pack_start(OwnedWidget::new(details), false, true, 0)?;
    let save = Button::new("Save");
    save.widget().set_size_request(112, 38);
    save.widget()
        .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
    side.pack_end(OwnedWidget::new(save), false, true, 0)?;
    body.pack_start(OwnedWidget::new(side), false, true, 0)?;
    Ok(body)
}

fn bind(obj: OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result<()> {
    obj.widget_state()
        .get_style_context()?
        .set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(child, screen, env)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let dir = std::env::args_os()
        .skip_while(|arg| arg != "--capture-dir")
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/event_gallery"));
    std::fs::create_dir_all(&dir)?;
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    for (variant, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let engine = StyleEngine::new(theme);
        for (name, title, width, height) in [
            ("window", "Título da janela", 520, 260),
            ("event", "New event", 664, 466),
        ] {
            let win = Window::new();
            win.set_title(Some(title))?;
            win.install_base_header_bar(Some(title), true)?;
            if name == "event" {
                win.set_child(Some(&OwnedWidget::new(event_body()?)))?;
            }
            let env = win.environment().style_environment();
            let _binding = engine.bind_screen(&env, &screen);
            bind(OwnedWidget::new(win.clone()), &screen, &env)?;
            for scale in [1, 2] {
                let surface =
                    win.render_offscreen_surface(width, height, ScaleFactor::new(scale, 1)?)?;
                let png = encode_png_rgba(
                    surface.dimensions(),
                    surface.pixels(),
                    RgbProfile::Srgb,
                    PngEncodeOptions::default(),
                )?;
                std::fs::write(
                    dir.join(format!("{name}_{variant}_{scale}x.png")),
                    png.bytes(),
                )?;
            }
            win.widget().destroy();
        }
    }
    Ok(())
}
