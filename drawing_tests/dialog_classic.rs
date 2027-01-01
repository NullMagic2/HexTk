//! Set HEXTK_CAPTURE_DIALOG_DIR to save the frames produced by the native widgets.
use hex_toolkit::{
    DialogButtonAlignment, DialogIcon, DialogWindow, MessageButtons, MessageDialog, MessageType,
    OwnedWidget, ResponseId,
    box_layout::BoxOrientation,
    check_button::CheckButton,
    color::RgbProfile,
    combo_box::ComboBoxText,
    gdk_desktop::{GdkDisplay, GdkScreen},
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    style_context::StyleEnvironment,
    theme::{StyleEngine, Theme, set_theme},
    widget::Label,
    widget_box::WidgetBox,
};
use std::{cell::Cell, path::PathBuf, rc::Rc};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
fn bind(obj: OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) -> Result {
    obj.widget_state()
        .get_style_context()?
        .set_screen(Some(screen), Some(env));
    for child in obj.all_children()? {
        bind(child, screen, env)?;
    }
    Ok(())
}

fn settings() -> Result<DialogWindow> {
    let dialog = DialogWindow::new(Some("Settings"), false)?;
    let content = dialog.get_content_area();
    content.set_spacing(12);
    let row = WidgetBox::new(BoxOrientation::Horizontal, 16);
    let view = ComboBoxText::new()?;
    for name in ["List", "Icons", "Compact"] {
        view.append_text(name)?;
    }
    view.set_active(Some(0))?;
    view.widget().set_size_request(-1, 36);
    row.pack_start(OwnedWidget::new(Label::new("Default view")), false, true, 0)?;
    row.pack_start(OwnedWidget::new(view), true, true, 0)?;
    content.pack_start(OwnedWidget::new(row), false, true, 0)?;
    let thumbs = CheckButton::new("Show file thumbnails");
    thumbs.set_active(true)?;
    content.pack_start(OwnedWidget::new(thumbs), false, true, 0)?;
    dialog.add_button("_OK", ResponseId::OK)?;
    dialog.add_button("_Cancel", ResponseId::CANCEL)?;
    dialog.set_default_response(ResponseId::OK)?;
    Ok(dialog)
}

fn render(dialog: &DialogWindow, theme: Theme, name: &str, width: u32, height: u32) -> Result {
    let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
    let win = dialog.window();
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    bind(OwnedWidget::new(win.clone()), &screen, &env)?;
    win.widget().show_all()?;
    assert!(win.snapshot().titlebar.is_some());
    let (min, nat) = win.widget().get_preferred_size()?;
    assert!(
        min.width <= width as i32 && min.height <= height as i32,
        "{name} {min:?} {nat:?}"
    );
    for (n, d, suffix) in [(1, 1, "1"), (3, 2, "1.5"), (2, 1, "2")] {
        let frame = win.render_offscreen_surface(width, height, ScaleFactor::new(n, d)?)?;
        if let Some(folder) = std::env::var_os("HEXTK_CAPTURE_DIALOG_DIR") {
            let png = encode_png_rgba(
                frame.dimensions(),
                frame.pixels(),
                RgbProfile::Srgb,
                PngEncodeOptions::default(),
            )?;
            std::fs::write(
                PathBuf::from(folder).join(format!("{name}-{suffix}x.png")),
                png.bytes(),
            )?;
        }
        let (w, h) = (frame.dimensions().width(), frame.dimensions().height());
        for (x, y) in [(0, 0), (0, h - 1), (w - 1, 0), (w - 1, h - 1)] {
            assert_eq!(frame.pixel(x, y).unwrap().alpha, 0);
            let radius = 20 * n / d;
            let mut partial = 0;
            for i in 0..radius {
                for j in 0..radius {
                    let p = frame.pixel(x.abs_diff(i), y.abs_diff(j)).unwrap();
                    if p.alpha > 0 && p.alpha < 255 {
                        partial += 1;
                        assert_ne!((p.red, p.green, p.blue), (0, 0, 0), "black fringe");
                    }
                }
            }
            assert!(
                partial >= radius,
                "{name} {suffix}x hard corner at {x},{y}: {partial}"
            );
        }
        let rect = |id| {
            dialog
                .get_widget_for_response(id)
                .unwrap()
                .widget_state()
                .allocation()
        };
        let ok = rect(ResponseId::OK);
        let cancel = rect(ResponseId::CANCEL);
        assert!(
            (ok.x + cancel.x + cancel.width - width as i32).abs() <= 1,
            "{name} not centered"
        );
        assert!(ok.x + ok.width < cancel.x && ok.y == cancel.y);
        assert!(
            cancel.x + cancel.width <= width as i32 - 16
                && cancel.y + cancel.height <= height as i32 - 16
        );
        let content = dialog.get_content_area().widget().allocation();
        assert!(content.y + content.height + 12 <= ok.y);
        assert!(dialog.take_error().is_none());
    }
    Ok(())
}

#[test]
fn classic_dialogs() -> Result {
    for (variant, theme) in [("Light", Theme::light()), ("Dark", Theme::dark())] {
        set_theme(theme.clone());
        let dialog = settings()?;
        render(
            &dialog,
            theme.clone(),
            &format!("DialogWindow-{variant}"),
            420,
            222,
        )?;
        let msg = MessageDialog::confirm_delete(
            Some(&dialog.window()),
            "Delete 5 items permanently?",
            "This action cannot be undone.",
        )?;
        let warning = msg.dialog();
        render(
            &warning,
            theme.clone(),
            &format!("MessageDialog-{variant}"),
            420,
            200,
        )?;
        assert!(!msg.get_image().unwrap().widget_state().is_visible());
        msg.set_icon(Some(DialogIcon::Warning))?;
        render(
            &warning,
            theme.clone(),
            &format!("Warning-{variant}"),
            420,
            200,
        )?;
        let icon = msg.get_image().unwrap().widget_state().allocation();
        let content = warning.get_content_area().widget().allocation();
        assert_eq!(icon.x + icon.width + 16, content.x);
        assert_eq!((icon.width, icon.height), (48, 48));
        assert!(matches!(
            msg.property("message-type"),
            Some(hex_toolkit::dialog::MessageValue::Type(
                MessageType::Warning
            ))
        ));
        assert!(warning.window().get_modal());
        assert_eq!(
            warning.get_response_for_widget(&warning.window().get_focus().unwrap().widget_state()),
            Some(ResponseId::CANCEL)
        );
        let default = warning.window().get_default_button().unwrap();
        assert_eq!(
            warning.get_response_for_widget(default.widget()),
            Some(ResponseId::CANCEL)
        );
        let response = Rc::new(Cell::new(ResponseId::NONE));
        let observed = response.clone();
        warning.connect_response(move |(_, id)| observed.set(*id));
        for id in [ResponseId::CANCEL, ResponseId::OK] {
            warning
                .get_widget_for_response(id)
                .unwrap()
                .downcast_ref::<hex_toolkit::widget::Button>()
                .unwrap()
                .clicked()?;
            assert_eq!(response.get(), id);
        }
        warning.window().widget().destroy();
        for (kind, icon, title, detail) in [
            (
                MessageType::Error,
                DialogIcon::Error,
                "Could not save the file",
                "Check your folder permissions.",
            ),
            (
                MessageType::Question,
                DialogIcon::Question,
                "Restore default settings?",
                "Your preferences will be reset.",
            ),
            (
                MessageType::Info,
                DialogIcon::Info,
                "Updates are available",
                "Open the update manager to install them.",
            ),
        ] {
            let example = MessageDialog::new(
                Some(&dialog.window()),
                kind,
                MessageButtons::OkCancel,
                title,
            )?;
            example.set_secondary_text(Some(detail))?;
            example.set_icon(Some(icon))?;
            render(
                &example.dialog(),
                theme.clone(),
                &format!("{icon:?}-{variant}"),
                420,
                200,
            )?;
            example.dialog().window().widget().destroy();
        }
        dialog.window().widget().destroy();
    }
    Ok(())
}

#[test]
fn realign_footer_and_replace_icon() -> Result {
    use DialogButtonAlignment::*;
    let message = MessageDialog::new(
        None,
        MessageType::Info,
        MessageButtons::OkCancel,
        "Open settings?",
    )?;
    let dialog = message.dialog();
    let win = dialog.window();
    win.widget().show_all()?;
    let button = |id| {
        dialog
            .get_widget_for_response(id)
            .unwrap()
            .widget_state()
            .allocation()
    };
    for width in [420, 531] {
        for alignment in [Left, Right, Center] {
            message.set_button_alignment(alignment)?;
            win.render_offscreen_surface(width, 200, ScaleFactor::new(1, 1)?)?;
            let first = button(ResponseId::OK);
            let last = button(ResponseId::CANCEL);
            assert_eq!(last.x - first.x - first.width, 10);
            let left = first.x;
            let right = width as i32 - last.x - last.width;
            match alignment {
                Left => assert_eq!(first.x, dialog.get_action_area().widget().allocation().x),
                Right => {
                    let area = dialog.get_action_area().widget().allocation();
                    assert_eq!(last.x + last.width, area.x + area.width);
                }
                Center => assert!((left - right).abs() <= 1),
            }
        }
    }
    let full = dialog.get_content_area().widget().allocation();
    dialog.set_icon(Some(DialogIcon::Info))?;
    let built_in = dialog.get_image().unwrap();
    let custom = OwnedWidget::new(Label::new("!"));
    custom.widget_state().set_visible(true)?;
    dialog.set_image(Some(custom.clone()))?;
    assert!(built_in.widget_state().is_destroyed());
    dialog.set_image(Some(custom.clone()))?;
    assert!(
        dialog
            .set_image(dialog.get_widget_for_response(ResponseId::OK))
            .is_err()
    );
    assert_eq!(
        message
            .get_image()
            .unwrap()
            .downcast_ref::<Label>()
            .unwrap()
            .label(),
        "!"
    );
    message.set_icon(None)?;
    assert!(custom.widget_state().is_destroyed());
    assert!(message.get_image().is_none());
    win.render_offscreen_surface(531, 200, ScaleFactor::new(1, 1)?)?;
    assert_eq!(dialog.get_content_area().widget().allocation(), full);
    win.widget().destroy();
    Ok(())
}

#[test]
fn header_actions_and_plain_messages_keep_their_own_layout() -> Result {
    let header = DialogWindow::new_with_buttons(
        Some("Preferences"),
        true,
        &[("Apply", ResponseId::APPLY), ("Cancel", ResponseId::CANCEL)],
    )?;
    header.window().widget().show_all()?;
    assert!(!header.get_action_area().widget().is_visible());
    let msg = MessageDialog::new(None, MessageType::Info, MessageButtons::Ok, "Ready")?;
    msg.dialog().window().widget().show_all()?;
    assert!(!msg.get_image().unwrap().widget_state().is_visible());
    assert!(
        msg.dialog()
            .get_widget_for_response(ResponseId::OK)
            .is_some()
    );
    Ok(())
}

#[test]
fn opaque_rounded_border_meets_the_fill_without_seams() -> Result {
    use hex_toolkit::{
        geometry::PixelDimensions,
        surface::{CpuSurface, RgbaPixel},
        widget::WidgetDrawContext,
    };
    use std::cell::RefCell;
    let size = PixelDimensions::new(48, 36)?;
    let target = Rc::new(RefCell::new(CpuSurface::new(size, RgbaPixel::TRANSPARENT)?));
    let ctx = WidgetDrawContext::new(target.clone(), size.bounds());
    let red = RgbaPixel::new(184, 24, 56, 255);
    ctx.fill_rounded_box(size.bounds(), 8., red, 1, red)?;
    let frame = target.borrow();
    for y in 0..8 {
        for x in 0..8 {
            let distance = (x as f64 - 7.5).hypot(y as f64 - 7.5);
            if distance < 7.5 {
                assert_eq!(frame.pixel(x, y), Some(red), "inner joint at {x},{y}");
            }
        }
    }
    Ok(())
}
