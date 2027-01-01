//! Keep global theme switches in a separate test process.
use hex_toolkit::{
    IconView, OwnedWidget, Window,
    color::RgbProfile,
    column_store::{ColumnListStore, ColumnType, ColumnValue},
    gdk_desktop::{GdkDisplay, GdkScreen},
    geometry::PixelDimensions,
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    surface::RgbaPixel,
    theme::{StyleEngine, Theme, set_theme},
};
use std::fs;

#[test]
fn live_icon_grid_follows_classic_and_respects_explicit_icon_themes()
-> Result<(), Box<dyn std::error::Error>> {
    // Two tiny themes exercise the installed-icon path even on hosts without Yaru.
    let root = std::env::temp_dir().join(format!("hextk-icon-grid-{}", std::process::id()));
    let orange = RgbaPixel::new(205, 77, 29, 255);
    let peach = RgbaPixel::new(255, 132, 72, 255);
    for (name, pixel) in [("Yaru", orange), ("Yaru-dark", peach)] {
        let theme = root.join(name);
        fs::create_dir_all(theme.join("places"))?;
        fs::write(
            theme.join("index.theme"),
            format!(
                "[Icon Theme]\nName={name}\nDirectories=places\n[places]\nSize=68\nType=Fixed\nContext=Places\n"
            ),
        )?;
        let png = encode_png_rgba(
            PixelDimensions::new(68, 68)?,
            &[pixel; 68 * 68],
            RgbProfile::Srgb,
            PngEncodeOptions::default(),
        )?;
        fs::write(theme.join("places/folder.png"), png.bytes())?;
    }

    set_theme(Theme::light());
    let win = Window::new();
    win.install_base_header_bar(Some("Files"), true)?;
    let icons = win.environment().icon_theme();
    icons.set_search_path(std::slice::from_ref(&root))?;
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String])?;
    store.insert_with_values(
        -1,
        &[
            (0, ColumnValue::String(Some("Notes".into()))),
            (1, ColumnValue::String(Some("folder".into()))),
        ],
    )?;
    let grid = IconView::new_with_icons(store.model(), 0, 1)?;
    win.set_child(Some(&OwnedWidget::new(grid.clone())))?;
    let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(Theme::light());
    engine.bind_screen(&env, &screen);
    for widget in [win.widget(), grid.widget()] {
        widget
            .get_style_context()?
            .set_screen(Some(&screen), Some(&env));
    }
    win.widget().show_all()?;
    for (theme, custom, expected) in [
        (Theme::light(), None, orange),
        (Theme::dark(), None, peach),
        (Theme::dark(), Some("Yaru"), orange),
        (Theme::dark(), None, peach),
        (Theme::light(), None, orange),
    ] {
        set_theme(theme.clone());
        engine.set_theme(theme);
        icons.set_custom_theme(custom)?;
        let frame = win.render_offscreen_surface(240, 208, ScaleFactor::default())?;
        let top = grid.widget().allocation().y as u32;
        assert_eq!(frame.pixel(85, top + 58), Some(expected));
        // A retained light palette would leave the caption dark on dark.
        let background = frame.pixel(10, top + 110).unwrap().red;
        assert!(
            (top + 98..top + 122).any(|y| (40..130).any(|x| frame
                .pixel(x, y)
                .unwrap()
                .red
                .abs_diff(background)
                > 100)),
            "low-contrast label after theme change"
        );
    }
    fs::remove_dir_all(root)?;
    Ok(())
}
