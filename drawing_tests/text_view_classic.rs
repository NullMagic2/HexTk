//! Native TextView gallery. Set HEXTK_CAPTURE_TEXTVIEW_DIR to save the report images.
use hex_toolkit::{
    OwnedWidget, TextView, Window,
    color::RgbProfile,
    gdk_desktop::{GdkDisplay, GdkScreen},
    gdk_event::{GdkEvent, GdkEventPayload, GdkEventType},
    png::{PngEncodeOptions, encode_png_rgba},
    scaling::ScaleFactor,
    scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy as Policy},
    style_context::StyleEnvironment,
    text_attributes::TextAttributeWrap,
    TextTagProperties,
    theme::{StyleEngine, Theme, set_theme},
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

const NOTES: &str = "The path to the lake
We reached the trailhead just as the morning mist began to lift. Beyond the pines, the trail opens onto a quiet beach.

Afternoon light
By four the breeze had settled. We stopped to sketch the view from the footbridge. The mountains reflected in the lake like folded paper.

The walk home
We followed the shoreline back to the village. A heron lifted from the reeds and disappeared into the trees.

Evening
We spread the sketches out on the table, still damp from the lake air. The last page had a tiny imprint of a fern.";

#[test]
fn field_notes_wrap_focus_and_scroll_policies() -> Result {
    for (mode, theme) in [("Light", Theme::light()), ("Dark", Theme::dark())] {
        set_theme(theme.clone());
        let win = Window::new();
        win.install_base_header_bar(Some("Field notes"), true)?;
        let view = TextView::new()?;
        view.set_pixels_inside_wrap(3);
        view.set_pixels_below_lines(4);
        let buffer = view.get_buffer();
        buffer.set_text(NOTES)?;
        buffer.create_tag(Some("heading"), TextTagProperties {
            font_weight: Some(700), ..Default::default()
        })?;
        for line in [0, 3, 6, 9] {
            let end = NOTES.lines().nth(line).unwrap().len();
            buffer.apply_tag_by_name("heading", buffer.iter_at_line(line), buffer.iter_at_line_offset(line, end))?;
        }
        let scroll = ScrolledWindow::new()?;
        let body = scroll.widget();
        body.set_margin_start(14);
        body.set_margin_end(14);
        body.set_margin_top(14);
        body.set_margin_bottom(14);
        let child = OwnedWidget::new(view.clone());
        scroll.add(child.clone())?;
        win.set_child(Some(&OwnedWidget::new(scroll.clone())))?;
        let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        engine.bind_screen(&env, &screen);
        bind(&OwnedWidget::new(win.clone()), &screen, &env)?;
        win.widget().show_all()?;
        let render = |n, d| win.render_offscreen_surface(480, 332, ScaleFactor::new(n, d).unwrap());
        let bars = || (scroll.hscrollbar().widget().is_child_visible(), scroll.vscrollbar().widget().is_child_visible());
        let initial = render(1, 1)?;
        assert_eq!(bars(), (false, true));
        let frame = body.get_style_context()?.capture()?.computed();
        assert_eq!(frame.border_width, 1);
        assert_ne!(frame.border_radii, Default::default());
        win.set_focus(Some(&child))?;
        let mut focus = GdkEvent::new(GdkEventType::FocusChange);
        focus.set_payload(GdkEventPayload::Focus { in_: true })?;
        view.widget().send_focus_change(&focus, true);
        assert!(view.widget().has_focus());
        let start = NOTES.find("morning mist").unwrap() as i64;
        buffer.select_range(buffer.iter_at_offset(start + 12)?, buffer.iter_at_offset(start)?)?;
        scroll.vscrollbar().set_value(0.)?;
        let capture = |state: &str, expected| -> Result {
            for (n, d, scale) in [(1, 1, "1"), (3, 2, "1.5"), (2, 1, "2")] {
                let surface = render(n, d)?;
                assert_eq!(bars(), expected, "{mode} {state} at {scale}x");
                if n == 1 {
                    assert_eq!(surface.pixel(14, 100), initial.pixel(14, 100));
                }
                if let Some(dir) = std::env::var_os("HEXTK_CAPTURE_TEXTVIEW_DIR") {
                    let png = encode_png_rgba(surface.dimensions(), surface.pixels(), RgbProfile::Srgb, PngEncodeOptions::default())?;
                    std::fs::write(PathBuf::from(dir).join(format!("TextView-{mode}-{state}-{scale}x.png")), png.bytes())?;
                }
            }
            Ok(())
        };
        capture("Wrapped", (false, true))?;
        let tail = buffer.iter_at_line_offset(1, 100);
        assert!(view.get_iter_location(tail)?.y > view.get_iter_location(buffer.iter_at_line(1))?.y);
        view.set_wrap_mode(TextAttributeWrap::None)?;
        capture("Unwrapped", (true, true))?;
        assert_eq!(view.get_iter_location(tail)?.y, view.get_iter_location(buffer.iter_at_line(1))?.y);
        view.set_wrap_mode(TextAttributeWrap::WordCharacter)?;
        buffer.set_text("A short note from the lake.")?;
        capture("Fits", (false, false))?;
        scroll.set_policies(ScrolledWindowPolicies { horizontal: Policy::Always, vertical: Policy::Always })?;
        capture("Forced", (true, true))?;
        for (horizontal, vertical, expected) in [
            (Policy::Always, Policy::Automatic, (true, false)),
            (Policy::Automatic, Policy::Always, (false, true)),
            (Policy::Automatic, Policy::Automatic, (false, false)),
        ] {
            scroll.set_policies(ScrolledWindowPolicies { horizontal, vertical })?;
            render(1, 1)?;
            assert_eq!(bars(), expected);
        }
        buffer.set_text(&format!("https://example.org/{}", "path".repeat(20)))?;
        for (width, needs_vertical) in [(190, true), (640, false), (190, true)] {
            win.render_offscreen_surface(width, 200, ScaleFactor::default())?;
            assert_eq!(bars(), (false, needs_vertical), "width {width}");
        }
        assert!(scroll.take_class_error().is_none());
        scroll.remove(&child)?;
        assert!(!body.get_style_context()?.has_class("text-editor"));
        win.widget().destroy();
    }
    set_theme(Theme::light());
    Ok(())
}
