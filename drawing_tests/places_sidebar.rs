//! Stock desktop places and live selection damage.
use hex_toolkit::{
    OwnedWidget, Place, PlaceKind, PlaceLocation, PlacesCatalog, PlacesSidebar, Window,
    color::RgbProfile,
    frame_pacing::GdkFrameClock,
    gdk_desktop::{GdkDisplay, GdkScreen},
    geometry::{GdkRectangle, PixelDimensions},
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    surface::{CpuSurface, RgbaPixel},
    theme::{StyleEngine, Theme},
    widget::WidgetDrawContext,
};
use std::{cell::RefCell, rc::Rc};

fn bind(obj: OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) {
    obj.widget_state()
        .get_style_context()
        .unwrap()
        .set_screen(Some(screen), Some(env));
    for child in obj.all_children().unwrap() {
        bind(child, screen, env);
    }
}

fn map_visible(obj: &OwnedWidget) -> Result<(), Box<dyn std::error::Error>> {
    let w = obj.widget_state();
    if w.is_visible() && w.is_child_visible() {
        w.set_mapped(true)?;
        for c in obj.all_children()? {
            map_visible(&c)?;
        }
    }
    Ok(())
}

#[test]
fn places_preserve_rows_and_draw_local_tides() -> Result<(), Box<dyn std::error::Error>> {
    use PlaceKind::*;
    for (slug, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        hex_toolkit::theme::set_theme(theme.clone());
        let mut catalog = PlacesCatalog::default();
        for (kind, title, icon) in [
            (Recent, "Recent", "document-open-recent-symbolic"),
            (Home, "Home", "user-home-symbolic"),
            (Desktop, "Desktop", "user-desktop-symbolic"),
            (UserDirectory, "Documents", "folder-documents-symbolic"),
            (UserDirectory, "Downloads", "folder-download-symbolic"),
            (UserDirectory, "Pictures", "folder-pictures-symbolic"),
            (Bookmark, "Projects", "folder-symbolic"),
            (Volume, "USB Drive", "drive-harddisk-symbolic"),
            (OtherLocations, "Other Locations", "list-add-symbolic"),
        ] {
            let loc = match kind {
                OtherLocations => None,
                Recent => Some(PlaceLocation::from_uri("recent:///")?),
                _ => Some(PlaceLocation::from_uri(&format!(
                    "file:///{}",
                    title.replace(' ', "%20")
                ))?),
            };
            let mut p = Place::entry(title, loc, kind, icon);
            if kind == Volume {
                p.used_percent = Some(52);
            }
            catalog.places.push(p);
        }
        let sidebar = PlacesSidebar::new(catalog)?;
        let rows = sidebar.rows();
        sidebar.set_location(rows[3].place.location.as_ref())?;
        let win = Window::new();
        win.install_base_header_bar(Some("Places"), true)?;
        win.set_child(Some(&OwnedWidget::new(sidebar.clone())))?;
        let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        let _binding = engine.bind_screen(&env, &screen);
        bind(OwnedWidget::new(win.clone()), &screen, &env);
        win.widget().show_all()?;
        let narrow = win.render_offscreen_surface(212, 420, ScaleFactor::default())?;
        let surface = win.render_offscreen_surface(236, 490, ScaleFactor::default())?;
        if let Ok(dir) = std::env::var("HEXTK_CAPTURE_PLACES_DIR") {
            let png = encode_png_rgba(
                surface.dimensions(),
                surface.pixels(),
                RgbProfile::Srgb,
                PngEncodeOptions::default(),
            )?;
            std::fs::write(format!("{dir}/places-{slug}.png"), png.bytes())?;
            let png = encode_png_rgba(
                narrow.dimensions(),
                narrow.pixels(),
                RgbProfile::Srgb,
                PngEncodeOptions::default(),
            )?;
            std::fs::write(format!("{dir}/places-narrow-{slug}.png"), png.bytes())?;
        }
        assert_eq!(
            rows[0].button.widget().allocation().y,
            rows[1].button.widget().allocation().y
        );
        assert!(sidebar.rows()[3].selected);
        rows[4].button.clicked()?;
        assert_eq!(sidebar.get_location(), rows[4].place.location);
        let current = sidebar.rows();
        assert!(!current[3].selected && current[4].selected);
        assert!(
            rows[4]
                .button
                .widget()
                .get_state_flags()
                .contains(hex_toolkit::widget::WidgetStateFlags::SELECTED)
        );
        let host = win.widget();
        let size = PixelDimensions::new(236, 490)?;
        host.size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: 236,
            height: 490,
        })?;
        let target = Rc::new(RefCell::new(CpuSurface::new(size, RgbaPixel::TRANSPARENT)?));
        let clock = GdkFrameClock::new();
        let clips = Rc::new(RefCell::new(Vec::new()));
        let seen = clips.clone();
        host.connect_draw(move |ev| {
            seen.borrow_mut().push(ev.context.clip);
            false
        })?;
        host.attach_frame_clock(
            &clock,
            Some(WidgetDrawContext::new(target.clone(), size.bounds())),
        )?;
        map_visible(&OwnedWidget::new(win.clone()))?;
        host.queue_draw()?;
        let epoch = clock.get_frame_time()? + 1_000_000;
        clock.drive_at(epoch)?;
        clips.borrow_mut().clear();
        let start = target.borrow().pixels().to_vec();
        for i in 1..=7 {
            clock.drive_at(epoch + i * 1_000_000)?;
        }
        let changed = start
            .iter()
            .zip(target.borrow().pixels())
            .filter(|(a, b)| a != b)
            .count();
        assert!(host.take_frame_class_error().is_none());
        assert!(host.take_frame_error().is_none());
        assert!(!clips.borrow().is_empty());
        assert!(changed > 1000 && changed < 236 * 48);
        assert!(clips.borrow().iter().all(|c| c.height() <= 48));
        sidebar.set_location(None)?;
        clock.drive_at(epoch + 7_100_000)?;
        clips.borrow_mut().clear();
        for i in 8..=14 {
            clock.drive_at(epoch + i * 1_000_000)?;
        }
        assert!(clips.borrow().is_empty(), "deselected row kept drawing");
        host.detach_frame_clock();
        let request = Rc::new(RefCell::new(None));
        let recorded = request.clone();
        sidebar.connect_action(move |action| {
            if let hex_toolkit::PlacesAction::UnmountVolume { location } = action {
                recorded.replace(Some(location.clone()));
            }
        });
        sidebar.eject(7)?;
        assert_eq!(request.take(), rows[7].place.location);
    }
    Ok(())
}
