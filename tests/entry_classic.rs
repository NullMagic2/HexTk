//! Native Classic account form. Set HEXTK_CAPTURE_ENTRY_DIR to save the report images.
use hex_toolkit::{
    HSeparator, OwnedWidget, Window,
    box_layout::BoxOrientation,
    color::RgbProfile,
    entry::Entry,
    gdk_desktop::{GdkDisplay, GdkScreen},
    gdk_event::{GdkEvent, GdkEventPayload, GdkEventType},
    grid::{Grid, GridAttachment},
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    theme::{StyleEngine, Theme, set_theme},
    widget::{Button, Label},
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
};
use std::path::PathBuf;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn bind(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result {
    obj.widget_state().get_style_context()?.set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(&child, screen, env)?;
    }
    Ok(())
}

#[test]
fn account_fields_keep_geometry_and_show_native_states() -> Result {
    for (mode, theme) in [("Light", Theme::light()), ("Dark", Theme::dark())] {
        set_theme(theme.clone());
        let win = Window::new();
        win.install_base_header_bar(Some("Account settings"), true)?;
        let root = WidgetBox::new(BoxOrientation::Vertical, 18);
        root.widget().set_margin_start(24);
        root.widget().set_margin_end(24);
        root.widget().set_margin_top(22);
        root.widget().set_margin_bottom(20);
        let grid = Grid::new();
        grid.set_column_spacing(16);
        grid.set_row_spacing(12);
        let name = Entry::new("Alex García")?;
        let email = Entry::new("alex@example.org")?;
        let alias = Entry::new("")?;
        alias.set_placeholder_text(Some("Optional"))?;
        let password = Entry::new("example123")?;
        password.set_visibility(false);
        let id = Entry::new("AX-2048")?;
        id.editable().set_editable(false);
        let server = Entry::new("Managed by system")?;
        server.widget().set_sensitive(false)?;
        let fields = [
            ("Display name", &name), ("Email", &email), ("Nickname", &alias),
            ("Password", &password), ("Account ID", &id), ("Server", &server),
        ];
        for (i, (title, entry)) in fields.iter().enumerate() {
            let label = Label::new(*title);
            label.set_xalign(1.0);
            label.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
            entry.widget().set_expand(WidgetLayoutAxis::Horizontal, true)?;
            grid.attach_object(OwnedWidget::new(label), GridAttachment::new(0, i as i32, 1, 1)?)?;
            grid.attach_object(OwnedWidget::new((*entry).clone()), GridAttachment::new(1, i as i32, 1, 1)?)?;
        }
        root.pack_start(OwnedWidget::new(grid), false, false, 0)?;
        root.pack_start(OwnedWidget::new(HSeparator::new()), false, false, 0)?;
        let buttons = WidgetBox::new(BoxOrientation::Horizontal, 10);
        buttons.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
        for caption in ["Apply", "Cancel"] {
            let button = Button::new(caption);
            button.widget().set_size_request(108, 38);
            buttons.pack_start(OwnedWidget::new(button), false, false, 0)?;
        }
        root.pack_start(OwnedWidget::new(buttons), false, false, 0)?;
        win.set_child(Some(&OwnedWidget::new(root)))?;
        let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        engine.bind_screen(&env, &screen);
        bind(&OwnedWidget::new(win.clone()), &screen, &env)?;
        win.widget().show_all()?;

        let render = |n, d| win.render_offscreen_surface(504, 456, ScaleFactor::new(n, d).unwrap());
        render(1, 1)?;
        let geometry = || (email.widget().allocation(), email.get_allocated_text_area().unwrap(), email.get_layout_offsets().unwrap());
        let before = geometry();
        let ctx = email.widget().get_style_context()?;
        let normal = ctx.capture()?.computed();
        assert_eq!(normal.border_width, 1);
        assert_ne!(normal.border_radii, Default::default());
        let masked = password.display_text();
        assert_eq!(masked.chars().count(), 10);
        assert!(masked.chars().all(|c| c == password.presentation().mask_character));
        assert_eq!(password.get_text()?, "example123");
        let readonly = id.widget().get_style_context()?;
        assert!(readonly.has_class("read-only"));
        assert_ne!(readonly.capture()?.computed().background, normal.background);
        assert_ne!(server.widget().get_style_context()?.capture()?.computed().color, normal.color);
        email.grab_focus_without_selecting()?;
        let mut focus = GdkEvent::new(GdkEventType::FocusChange);
        focus.set_payload(GdkEventPayload::Focus { in_: true })?;
        email.widget().send_focus_change(&focus, true);
        email.editable().select_region(5, Some(12));
        assert!(email.widget().has_focus());
        for (n, d, scale) in [(1, 1, "1"), (3, 2, "1.5"), (2, 1, "2")] {
            let surface = render(n, d)?;
            assert_eq!(geometry(), before);
            let focused = ctx.capture()?.computed();
            assert_eq!(focused.border_width, 2);
            assert_ne!(focused.border, normal.border);
            for (_, e) in fields {
                let a = e.widget().allocation();
                assert_eq!((a.x, a.width, a.height), (before.0.x, before.0.width, before.0.height));
                assert!(a.height >= 38);
            }
            if let Some(dir) = std::env::var_os("HEXTK_CAPTURE_ENTRY_DIR") {
                let png = encode_png_rgba(surface.dimensions(), surface.pixels(), RgbProfile::Srgb, PngEncodeOptions::default())?;
                std::fs::write(PathBuf::from(dir).join(format!("Entry-{mode}-{scale}x.png")), png.bytes())?;
            }
        }
        id.editable().set_editable(true);
        assert!(!readonly.has_class("read-only"));
        assert_eq!(readonly.capture()?.computed().background, normal.background);
        win.widget().destroy();
    }
    set_theme(Theme::light());
    Ok(())
}
