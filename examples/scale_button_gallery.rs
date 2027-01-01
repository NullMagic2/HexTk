//! Native ScaleButton and VolumeButton. Pass an output directory, optional PNG path and optional --volume, or --levels / --spinner / --headerbar and an output directory.
use hex_toolkit::{
    Fixed, Label, OwnedWidget, RgbProfile, Scale, ScaleButton, VolumeButton, Window,
    box_layout::BoxOrientation::{Horizontal, Vertical},
    gdk_desktop::{GdkDisplay, GdkScreen},
    geometry::PixelDimensions,
    image::{Image, load_image_file_pixels},
    png::{PngDecodeOptions, PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    theme::{StyleEngine, Theme, set_theme},
};
use std::path::PathBuf;
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn bind(obj: OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result {
    obj.widget_state().get_style_context()?.set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(child, screen, env)?;
    }
    Ok(())
}
fn main() -> Result {
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    let volume = std::env::args_os().any(|arg| arg == "--volume");
    let mut args = std::env::args_os().skip(1).filter(|arg| arg != "--volume").peekable();
    if args.next_if(|a| a == "--headerbar").is_some() {
        let out = PathBuf::from(args.next().expect("output directory"));
        std::fs::create_dir_all(&out)?;
        return capture_headerbar(&out, &screen);
    }
    if args.next_if(|a| a == "--spinner").is_some() {
        let out = PathBuf::from(args.next().expect("output directory"));
        std::fs::create_dir_all(&out)?;
        return capture_spinner(&out, &screen);
    }
    if args.next_if(|a| a == "--levels").is_some() {
        let out = PathBuf::from(args.next().expect("output directory"));
        std::fs::create_dir_all(&out)?;
        return capture_levels(&out, &screen);
    }
    let prefix = if volume { "volume_button" } else { "scale_button" };
    let out = PathBuf::from(args.next().expect("output directory"));
    std::fs::create_dir_all(&out)?;
    let path = args.next().map(PathBuf::from).unwrap_or_else(|| "apps/hexface/assets/verano/ocaso.png".into());
    let photo = load_image_file_pixels(&path, PngDecodeOptions::pixbuf())?;
    for (variant, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let engine = StyleEngine::new(theme);
        let win = Window::new();
        let title = if volume { "Ocaso.mp4".into() } else { path.file_name().unwrap().to_string_lossy() };
        win.set_title(Some(&title))?;
        win.install_base_header_bar(Some(&title), true)?;
        let panel = Fixed::new();
        let picture = Image::new_from_scaled_pixels(photo.clone(), PixelDimensions::new(448, 252)?)?;
        panel.put(&OwnedWidget::new(picture), 16, 16)?;
        let (control, value) = if volume {
            let play = Label::new("▶");
            play.widget().set_size_request(22, 38);
            panel.put(&OwnedWidget::new(play), 18, 282)?;
            let seek = Scale::with_range(Horizontal, 0., 84., 1.)?;
            seek.set_draw_value(false)?;
            seek.set_value(42.)?;
            seek.widget().set_size_request(115, 38);
            panel.put(&OwnedWidget::new(seek), 47, 282)?;
            let time = Label::new("0:42");
            time.widget().set_size_request(-1, 38);
            panel.put(&OwnedWidget::new(time), 174, 282)?;
            let speaker = VolumeButton::new(None)?;
            speaker.set_value(0.68)?;
            let value = speaker.percentage_label();
            let scale = speaker.scale_button();
            panel.put(&OwnedWidget::new(speaker), 414, 282)?;
            (scale, value)
        } else {
            let label = Label::new("Brightness");
            label.widget().set_size_request(-1, 38);
            panel.put(&OwnedWidget::new(label), 20, 282)?;
            let control = ScaleButton::with_range(0., 100., 1.)?;
            control.widget().set_tooltip_text(Some("Adjust brightness"))?;
            let value = Label::new("");
            value.set_xalign(1.);
            let readout = value.clone();
            control.connect_value_changed(move |v| readout.set_text(format!("{v:.0}%")).unwrap());
            control.set_value(68.)?;
            panel.put(&OwnedWidget::new(control.clone()), 414, 282)?;
            (control, value)
        };
        value.widget().set_size_request(68, 38);
        panel.put(&OwnedWidget::new(value), 335, 282)?;
        win.set_child(Some(&OwnedWidget::new(panel)))?;
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, &screen);
        bind(OwnedWidget::new(win.clone()), &screen, &env)?;
        bind(OwnedWidget::new(control.get_popup()), &screen, &env)?;
        let mut states = vec![("closed", Vertical), ("vertical", Vertical), ("horizontal", Horizontal)];
        if volume {
            states.push(("muted", Horizontal));
        }
        for (state, o) in states {
            if state == "muted" {
                control.set_value(0.)?;
            }
            control.set_orientation(o)?;
            for n in [1, 2] {
                // The offscreen window is unmapped after each capture.
                if matches!(state, "vertical" | "horizontal") {
                    control.popup()?;
                }
                let surface = win.render_offscreen_surface(480, 384, ScaleFactor::new(n, 1)?)?;
                if let Some(e) = control.take_error() {
                    return Err(e.into());
                }
                let png = encode_png_rgba(
                    surface.dimensions(),
                    surface.pixels(),
                    RgbProfile::Srgb,
                    PngEncodeOptions::default(),
                )?;
                std::fs::write(out.join(format!("{prefix}_{variant}_{state}_{n}x.png")), png.bytes())?;
                control.popdown()?;
            }
        }
        win.widget().destroy();
    }
    Ok(())
}

fn capture_levels(out: &std::path::Path, screen: &GdkScreen) -> Result {
    use hex_toolkit::{LevelBar, LevelBarMode, SectionHeading, header_bar::HeaderBarDecorationContext, svg::SvgDocument};
    for (variant, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let stroke = if theme.variant.is_dark() { "#E6EBF5" } else { "#202630" };
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="{stroke}" stroke-width="1.8" stroke-linecap="round"><rect x="8" y="1.5" width="8" height="14" rx="4"/><path d="M4.5 11a7.5 7.5 0 0 0 15 0M12 18.5v4M8.5 22.5h7"/></svg>"#);
        let icon = std::sync::Arc::new(SvgDocument::parse(svg.as_bytes())?.render(48, 48, None)?);
        let win = Window::new();
        let title = "Input level";
        win.set_title(Some(title))?;
        win.set_resizable(false);
        win.install_base_header_bar(Some(title), true)?.synchronize_window_controls(HeaderBarDecorationContext {
            is_toplevel: true, sovereign: false, resizable: false, deletable: true, maximized: false,
            window_icon_available: false, application_menu_available: false, shell_shows_application_menu: false,
        }, Some(":close"))?;
        let panel = Fixed::new();
        for (y, heading, mode, value) in [
            (0, "Continuous", LevelBarMode::Continuous, 6.5),
            (121, "Discrete", LevelBarMode::Discrete, 7.0),
        ] {
            let section = SectionHeading::new(heading);
            section.widget().set_size_request(360, 24);
            panel.put(&OwnedWidget::new(section), 23, y + 16)?;
            let mic = Image::new_from_scaled_pixels(icon.clone(), PixelDimensions::new(24, 24)?)?;
            panel.put(&OwnedWidget::new(mic), 23, y + 51)?;
            let label = Label::new("Microphone");
            label.widget().set_size_request(-1, 24);
            panel.put(&OwnedWidget::new(label), 59, y + 51)?;
            let readout = Label::new(format!("{:.0}%", value * 10.));
            readout.set_xalign(1.);
            readout.widget().set_size_request(56, 24);
            panel.put(&OwnedWidget::new(readout), 327, y + 51)?;
            let level = LevelBar::new_for_interval(0., 10.)?;
            level.set_mode(mode)?;
            level.set_value(value)?;
            level.widget().set_size_request(360, -1);
            panel.put(&OwnedWidget::new(level), 23, y + 92)?;
        }
        win.set_child(Some(&OwnedWidget::new(panel)))?;
        let engine = StyleEngine::new(theme);
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, screen);
        bind(OwnedWidget::new(win.clone()), screen, &env)?;
        for n in [1, 2] {
            let surface = win.render_offscreen_surface(408, 312, ScaleFactor::new(n, 1)?)?;
            let png = encode_png_rgba(surface.dimensions(), surface.pixels(), RgbProfile::Srgb, PngEncodeOptions::default())?;
            std::fs::write(out.join(format!("levelbar_{variant}_{n}x.png")), png.bytes())?;
        }
        win.widget().destroy();
    }
    Ok(())
}

fn capture_spinner(out: &std::path::Path, screen: &GdkScreen) -> Result {
    use hex_toolkit::Spinner;
    for (variant, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let win = Window::new();
        win.set_title(Some("File browser"))?;
        win.install_base_header_bar(Some("File browser"), true)?;
        let panel = Fixed::new();
        for (size, x, y) in [(216, 53, 14), (28, 92, 250)] {
            let spinner = Spinner::new();
            spinner.widget().set_size_request(size, size);
            spinner.start()?;
            panel.put(&OwnedWidget::new(spinner), x, y)?;
        }
        let status = Label::new("Loading files…");
        status.widget().set_size_request(-1, 28);
        panel.put(&OwnedWidget::new(status), 132, 250)?;
        win.set_child(Some(&OwnedWidget::new(panel)))?;
        let engine = StyleEngine::new(theme);
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, screen);
        bind(OwnedWidget::new(win.clone()), screen, &env)?;
        for n in [1, 2] {
            let surface = win.render_offscreen_surface(324, 350, ScaleFactor::new(n, 1)?)?;
            let png = encode_png_rgba(surface.dimensions(), surface.pixels(), RgbProfile::Srgb, PngEncodeOptions::default())?;
            std::fs::write(out.join(format!("spinner_{variant}_{n}x.png")), png.bytes())?;
        }
        win.widget().destroy();
    }
    Ok(())
}

#[path = "common/field_notes.rs"]
mod field_notes;

fn capture_headerbar(out: &std::path::Path, screen: &GdkScreen) -> Result {
    use hex_toolkit::{HeaderBarVariant, Separator, ToggleButton};
    for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let win = Window::new();
        win.set_title(Some("Field notes"))?;
        let bar = win.install_base_header_bar(Some("Field notes"), true)?;
        field_notes::add_actions(&bar, name == "dark")?;
        let panel = Fixed::new();
        let note = ToggleButton::new("Field notes");
        note.button().set_image(Some(&field_notes::icon("M4 2H12L16 6V18H4Z M12 2V6H16 M7 10H13 M7 13H13", name == "dark")?))?;
        note.button().set_always_show_image(true)?;
        note.set_active(true)?;
        note.widget().set_size_request(148, 36);
        panel.put(&OwnedWidget::new(note), 12, 16)?;
        let rule = Separator::new(Vertical);
        rule.widget().set_size_request(1, 68);
        panel.put(&OwnedWidget::new(rule), 172, 0)?;
        let text = Label::new("The morning mist lifted over the lake.");
        text.widget().set_size_request(-1, 36);
        panel.put(&OwnedWidget::new(text), 190, 16)?;
        win.set_child(Some(&OwnedWidget::new(panel)))?;
        let engine = StyleEngine::new(theme);
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, screen);
        bind(OwnedWidget::new(win.clone()), screen, &env)?;
        for (mode, variant) in [("flat", HeaderBarVariant::FlatActions), ("title", HeaderBarVariant::TitleOnly)] {
            bar.set_variant(variant)?;
            for n in [1, 2] {
                let surface = win.render_offscreen_surface(560, 116, ScaleFactor::new(n, 1)?)?;
                let png = encode_png_rgba(surface.dimensions(), surface.pixels(), RgbProfile::Srgb, PngEncodeOptions::default())?;
                std::fs::write(out.join(format!("headerbar_{mode}_{name}_{n}x.png")), png.bytes())?;
            }
        }
        win.widget().destroy();
    }
    Ok(())
}
