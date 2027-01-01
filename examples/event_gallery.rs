//! Render the base calendar, a long entry, and its native confirmation dialog.
//! cargo run --example event_gallery -- --capture-dir target/event_gallery
use hex_toolkit::{
    Calendar, CalendarDate, CalendarEntry, ColorFan, ColorEditor, ColorButton, ColorButtonVariant, ColorChooserDialog,
    ColorPalette, GdkRgba, OwnedWidget, PlusPosition, RgbProfile, SwatchShape, Window,
    box_layout::BoxOrientation::{Horizontal, Vertical},
    gdk_desktop::{GdkDisplay, GdkScreen},
    label_decoration::SectionHeading,
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    theme::{StyleEngine, Theme, set_theme},
    widget_box::WidgetBox,
    widget_layout::WidgetMargins,
};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn bind(obj: OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result<()> {
    obj.widget_state()
        .get_style_context()?
        .set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(child, screen, env)?;
    }
    Ok(())
}

fn capture(win: &Window, name: &str, width: u32, height: u32, dir: &Path) -> Result<()> {
    win.widget().show_all()?;
    println!("{name} minimum {:?}", win.widget().get_preferred_size()?);
    for (n, d, suffix) in [(1, 1, "1"), (3, 2, "1.5"), (2, 1, "2")] {
        let surface = win.render_offscreen_surface(width, height, ScaleFactor::new(n, d)?)?;
        let png = encode_png_rgba(
            surface.dimensions(),
            surface.pixels(),
            RgbProfile::Srgb,
            PngEncodeOptions::default(),
        )?;
        std::fs::write(dir.join(format!("{name}_{suffix}x.png")), png.bytes())?;
    }
    Ok(())
}

fn color_buttons(
    screen: &GdkScreen,
    engine: &StyleEngine,
    variant: &str,
    dir: &Path,
    style: ColorButtonVariant,
) -> Result<()> {
    let win = Window::new();
    win.set_title(Some("Editor colors"))?;
    win.install_base_header_bar(Some("Editor colors"), true)?;
    let row = WidgetBox::new(Horizontal, 12);
    row.set_homogeneous(true)?;
    row.widget().set_margins(WidgetMargins {
        left: 20,
        right: 20,
        top: 19,
        bottom: 20,
    });
    let (name, colors): (_, &[(&str, &str)]) = match style {
        ColorButtonVariant::Square => (
            "color_square",
            &[
                ("Links", "#2e68b3"),
                ("Comments", "#3e948a"),
                ("Selection", "#6f3cc2"),
            ],
        ),
        ColorButtonVariant::Dial => (
            "color_button",
            &[
                ("Background", "#31261d"),
                ("Text", "#d8c6a9"),
                ("Links", "#3465a4"),
                ("Selection", "#7258e5"),
            ],
        ),
    };
    for &(label, hex) in colors {
        let column = WidgetBox::new(Vertical, 8);
        let button = ColorButton::with_variant(style)?;
        button.set_rgba(GdkRgba::parse(hex)?)?;
        button.set_title(Some(label))?;
        let caption = hex_toolkit::Label::new(label);
        caption.set_mnemonic_widget(Some(&button.widget()))?;
        column.pack_start(OwnedWidget::new(button), false, true, 0)?;
        column.pack_start(OwnedWidget::new(caption), false, true, 0)?;
        row.pack_start(OwnedWidget::new(column), true, true, 0)?;
    }
    win.set_child(Some(&OwnedWidget::new(row)))?;
    let env = win.environment().style_environment();
    let _binding = engine.bind_screen(&env, screen);
    bind(OwnedWidget::new(win.clone()), screen, &env)?;
    capture(&win, &format!("{name}_{variant}"), 480, 170, dir)?;
    win.widget().destroy();
    Ok(())
}

fn chooser(screen: &GdkScreen, engine: &StyleEngine, variant: &str, dir: &Path) -> Result<()> {
    let parent = Window::new();
    let dialog = ColorChooserDialog::new(Some("Choose a color"), Some(&parent))?;
    let win = dialog.window();
    for hex in [
        "#465169", "#c285ff", "#77255c", "#649bd4", "#91edce", "#ffca65", "#ff897f",
    ] {
        dialog.set_rgba(GdkRgba::parse(hex)?)?;
    }
    dialog.set_rgba(GdkRgba::parse("#0879ed")?)?;
    let env = win.environment().style_environment();
    let _binding = engine.bind_screen(&env, screen);
    bind(OwnedWidget::new(win.clone()), screen, &env)?;
    win.widget().show_all()?;
    let (_, size) = win.widget().get_preferred_size()?;
    for (name, shape) in [
        ("round", SwatchShape::Round),
        ("square", SwatchShape::Square),
    ] {
        dialog.set_shape(shape)?;
        capture(
            &win,
            &format!("chooser_{name}_{variant}"),
            size.width as u32,
            size.height as u32,
            dir,
        )?;
    }
    win.widget().destroy();
    parent.widget().destroy();
    Ok(())
}

fn palettes(screen: &GdkScreen, engine: &StyleEngine, variant: &str, dir: &Path) -> Result<()> {
    let win = Window::new();
    win.set_title(Some("Color swatches"))?;
    win.install_base_header_bar(Some("Color swatches"), true)?;
    let body = WidgetBox::new(Vertical, 22);
    body.widget().set_margins(WidgetMargins {
        left: 22,
        right: 22,
        top: 18,
        bottom: 22,
    });
    let mut palettes = Vec::new();
    for (name, shape) in [
        ("Round", SwatchShape::Round),
        ("Rounded square", SwatchShape::Square),
    ] {
        let palette = ColorPalette::with_swatch_size(
            &[
                ("Azure", GdkRgba::parse("#0879f7")?),
                ("Lagoon", GdkRgba::parse("#05b9be")?),
                ("Mint", GdkRgba::parse("#6cdea9")?),
                ("Marigold", GdkRgba::parse("#f8c952")?),
                ("Coral", GdkRgba::parse("#ff887b")?),
                ("Orchid", GdkRgba::parse("#d660aa")?),
                ("Iris", GdkRgba::parse("#7656d9")?),
            ],
            52,
        )?;
        palette.set_shape(shape)?;
        palettes.push(palette.clone());
        let column = WidgetBox::new(Vertical, 10);
        let heading = SectionHeading::new(name);
        heading.widget().set_size_request(-1, 25);
        column.pack_start(heading.into_owned_widget(), false, true, 0)?;
        column.pack_start(OwnedWidget::new(palette), false, true, 0)?;
        body.pack_start(OwnedWidget::new(column), false, true, 0)?;
    }
    win.set_child(Some(&OwnedWidget::new(body)))?;
    let env = win.environment().style_environment();
    let _binding = engine.bind_screen(&env, screen);
    bind(OwnedWidget::new(win.clone()), screen, &env)?;
    win.widget().show_all()?;
    let (_, size) = win.widget().get_preferred_size()?;
    for (name, position) in [
        ("palette", PlusPosition::Right),
        ("palette_left", PlusPosition::Left),
    ] {
        for palette in &palettes {
            palette.set_plus_position(position)?;
        }
        capture(
            &win,
            &format!("{name}_{variant}"),
            size.width as u32,
            size.height as u32,
            dir,
        )?;
    }
    win.widget().destroy();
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
        for style in [ColorButtonVariant::Dial, ColorButtonVariant::Square] {
            color_buttons(&screen, &engine, variant, &dir, style)?;
        }
        palettes(&screen, &engine, variant, &dir)?;
        chooser(&screen, &engine, variant, &dir)?;
        let editor = ColorEditor::new()?;
        editor.set_rgba(GdkRgba::parse("#6a87b8")?)?;
        let dialog = editor.dialog(None)?;
        editor.set_rgba(GdkRgba::parse("#3877cf")?)?;
        let win = dialog.window();
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, &screen);
        bind(OwnedWidget::new(win.clone()), &screen, &env)?;
        win.widget().show_all()?;
        let (_, size) = win.widget().get_preferred_size()?;
        capture(&win, &format!("editor_{variant}"), size.width as u32, size.height as u32, &dir)?;
        win.widget().destroy();
        let fan = ColorFan::new()?;
        fan.set_rgba(GdkRgba { alpha: 0.6, ..GdkRgba::parse("#3877cf")? })?;
        let picker = fan.dialog(None)?;
        let win = picker.window();
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, &screen);
        bind(OwnedWidget::new(win.clone()), &screen, &env)?;
        win.widget().show_all()?;
        let (_, size) = win.widget().get_preferred_size()?;
        capture(&win, &format!("fan_{variant}"), size.width as u32, size.height as u32, &dir)?;
        win.widget().destroy();
        let date = CalendarDate {
            year: 2026,
            month: 11,
            day: 23,
        };
        let cal = Calendar::with_date(date, 0)?;
        cal.set_holiday(CalendarDate { day: 25, ..date }, true)?;
        for (day, color, text) in [
            (8, "#00bbbc", "Team lunch"),
            (16, "#7354da", "Project demo"),
            (
                23,
                "#0879ed",
                "Design review\n\nReview the new calendar and notification settings with the team.",
            ),
        ] {
            cal.set_entry(
                CalendarDate { day, ..date },
                CalendarEntry {
                    details: text.into(),
                    color: GdkRgba::parse(color)?,
                    reminder_minutes: Some(10),
                },
            )?;
        }
        let win = Window::new();
        win.set_title(Some("Calendar"))?;
        win.install_base_header_bar(Some("Calendar"), true)?;
        win.set_child(Some(&OwnedWidget::new(cal.clone())))?;
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, &screen);
        bind(OwnedWidget::new(win.clone()), &screen, &env)?;
        capture(&win, &format!("event_{variant}"), 820, 520, &dir)?;
        println!(
            "grid {:?} colors {:?} details {:?} Save {:?} Delete {:?}",
            cal.grid().widget().allocation(),
            cal.colors().widget().allocation(),
            cal.details_scroll().widget().allocation(),
            cal.save_button().widget().allocation(),
            cal.delete_button().widget().allocation()
        );
        cal.colors().set_shape(SwatchShape::Square)?;
        capture(&win, &format!("square_{variant}"), 820, 520, &dir)?;
        cal.colors().set_shape(SwatchShape::Round)?;
        let prompt = cal.request_delete()?.unwrap();
        bind(OwnedWidget::new(prompt.window()), &screen, &env)?;
        capture(
            &prompt.window(),
            &format!("delete_{variant}"),
            460,
            200,
            &dir,
        )?;
        prompt.response(hex_toolkit::ResponseId::CANCEL)?;
        cal.details().get_buffer().set_text("Design review\n\nCheck the calendar in both themes. Confirm that reminders retain their settings when moving between dates.\n\nReview the color choices for work and personal events. Try a long description, then switch months and return to this day.\n\nFollow up with the team about the notification schedule.")?;
        capture(&win, &format!("details_{variant}"), 820, 520, &dir)?;
        win.widget().destroy();
    }
    Ok(())
}
