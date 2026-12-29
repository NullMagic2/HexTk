//! Render Classic's native progress bar in a transfer dialog at the requested scale.
//! cargo run --example progress_bar_gallery -- reports/concepts/ProgressBar 2
use hex_toolkit::{
    Button, Label, OwnedWidget, ProgressBar, WidgetBox, Window,
    box_layout::BoxOrientation,
    color::RgbProfile,
    gdk_desktop::{GdkDisplay, GdkScreen},
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    theme::{StyleEngine, Theme, ThemeVariant, set_theme},
};
use std::path::PathBuf;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn bind(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result<()> {
    obj.widget_state()
        .get_style_context()?
        .set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(&child, screen, env)?;
    }
    Ok(())
}

fn row(left: &str, right: &str) -> Result<WidgetBox> {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 8);
    for (s, alignment) in [(left, 0.), (right, 1.)] {
        let label = Label::new(s);
        label.set_xalign(alignment);
        row.pack_start(OwnedWidget::new(label), true, true, 0)?;
    }
    Ok(row)
}

fn main() -> Result<()> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/progress".into()),
    );
    std::fs::create_dir_all(&dir)?;
    let n = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "1".into())
        .parse::<u32>()?;
    let scale = ScaleFactor::new(n, 1)?;
    for (variant, mode) in [
        (ThemeVariant::Light, "Light"),
        (ThemeVariant::Dark, "Dark"),
    ] {
        let theme = Theme::for_variant(variant);
        set_theme(theme.clone());
        let win = Window::new();
        win.set_title(Some("File transfer"))?;
        win.install_base_header_bar(Some("File transfer"), true)?;
        let content = WidgetBox::new(BoxOrientation::Vertical, 13);
        let body = content.widget();
        // Align the percentage and actions with the 446 px track.
        body.set_margin_start(51);
        body.set_margin_end(51);
        body.set_margin_top(22);
        body.set_margin_bottom(18);
        let bar = ProgressBar::new();
        bar.set_fraction(667. / 960.);
        let summary = row("Copying 24 images", "69%")?;
        let summary_row = summary.widget();
        summary_row.set_margin_start(10);
        content.pack_start(OwnedWidget::new(summary), false, true, 0)?;
        content.pack_start(OwnedWidget::new(bar.clone()), false, true, 0)?;
        let details = row("667 MB of 960 MB", "15 s left")?;
        let details_row = details.widget();
        details_row.set_margin_start(12);
        details_row.set_margin_top(12);
        details_row.set_margin_end(8);
        content.pack_start(OwnedWidget::new(details), false, true, 0)?;
        let actions = WidgetBox::new(BoxOrientation::Horizontal, 10);
        actions.widget().set_margin_top(10);
        let buttons = [Button::new("Cancel"), Button::new("Pause")];
        for b in &buttons {
            b.widget().set_size_request(114, 38);
            actions.pack_end(OwnedWidget::new(b.clone()), false, true, 0)?;
        }
        content.pack_end(OwnedWidget::new(actions), false, true, 0)?;
        win.set_child(Some(&OwnedWidget::new(content)))?;
        let display = GdkDisplay::new(":99")?;
        let screen = GdkScreen::new(&display, 0, ":99.0")?;
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        let _binding = engine.bind_screen(&env, &screen);
        bind(&OwnedWidget::new(win.clone()), &screen, &env)?;
        let surface = win.render_offscreen_surface(550, 256, scale)?;
        if let Some(e) = bar.take_class_error() {
            return Err(e.into());
        }
        let track = bar.widget().allocation();
        assert_eq!(details_row.allocation().y - track.y - track.height, 25);
        for (row, start, end) in [(summary_row, 10, 0), (details_row, 12, 8)] {
            let r = row.allocation();
            assert_eq!(r.x, track.x + start);
            assert_eq!(r.x + r.width, track.x + track.width - end);
        }
        for b in &buttons {
            let r = b.widget().allocation();
            assert_eq!((r.width, r.height), (114, 38));
        }
        let cancel = buttons[0].widget().allocation();
        assert_eq!(cancel.x + cancel.width, track.x + track.width);
        println!("{mode} {n}x bar {track:?}");
        let png = encode_png_rgba(
            surface.dimensions(),
            surface.pixels(),
            RgbProfile::Srgb,
            PngEncodeOptions::default(),
        )?;
        std::fs::write(
            dir.join(format!("ProgressBar-{mode}-{n}x.png")),
            png.bytes(),
        )?;
        win.widget().destroy();
    }
    Ok(())
}
