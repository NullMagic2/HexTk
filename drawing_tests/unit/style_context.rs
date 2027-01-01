use super::*;
use crate::gdk_desktop::GdkDisplay;

fn context_for(screen: &GdkScreen, env: &StyleEnvironment, name: &str, classes: &[&str]) -> (WidgetState, StyleContext) {
    let widget = WidgetState::new();
    let ctx = StyleContext::new(&widget, name, None, classes, CssState::default()).unwrap();
    ctx.set_screen(Some(screen), Some(env));
    (widget, ctx)
}

#[test]
fn alternate_font_state_preserves_the_captured_style() {
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let env = StyleEnvironment::new();
    let app = CssProvider::new();
    app.load_from_data("label { font-size: 12px; } label:hover { font-size: 18px; }", STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    env.add_css_provider_for_screen(&screen, &app, STYLE_PROVIDER_PRIORITY_APPLICATION);
    let (_w, label) = context_for(&screen, &env, "label", &[]);
    let (hover, original) = label.font_and_capture(WidgetPathState::PRELIGHT, true).unwrap();
    assert_eq!(hover.unwrap().size, 18 * TEXT_FONT_SCALE);
    assert_eq!(original.computed().font_size, 12.0);
    assert_eq!(label.get_font_for_render(WidgetPathState::NORMAL).unwrap().unwrap().size, 12 * TEXT_FONT_SCALE);
}

#[test]
fn fallback_theme_defaults_apply_and_yield_to_higher_priorities() {
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let env = StyleEnvironment::new();

    let (_w, window) = context_for(&screen, &env, "window", &[]);
    assert_eq!(window.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0xed, 0xee, 0xf0, 0xff));
    assert_eq!(window.get_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0x20, 0x23, 0x29, 0xff));

    let (_p, popup) = context_for(&screen, &env, "window", &["popup"]);
    assert_eq!(popup.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel().alpha, 0);

    let (_b, button) = context_for(&screen, &env, "button", &[]);
    assert_eq!(button.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), crate::theme::Theme::light().button_face().pixel());
    assert_eq!(button.get_background_color(WidgetPathState::PRELIGHT).unwrap().to_pixel(), RgbaPixel::new(0xd8, 0xe5, 0xf8, 0xff));
    assert_eq!(button.get_border_color(WidgetPathState::FOCUSED).unwrap().to_pixel(), RgbaPixel::new(0x38, 0x69, 0xbb, 0xff));
    let pad = button.get_padding(WidgetPathState::NORMAL).unwrap();
    assert_eq!((pad.top, pad.right, pad.bottom, pad.left), (5, 9, 5, 9));

    let (_e, entry) = context_for(&screen, &env, "entry", &[]);
    assert_eq!(entry.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0xff, 0xff, 0xff, 0xff));
    assert_eq!(entry.get_border_color(WidgetPathState::FOCUSED).unwrap().to_pixel(), RgbaPixel::new(0x38, 0x69, 0xbb, 0xff));

    let (_t, textview) = context_for(&screen, &env, "textview", &[]);
    assert_eq!(textview.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0xff, 0xff, 0xff, 0xff));

    let app = CssProvider::new();
    app.load_from_data("window { background-color: #112233; } button { background-color: #445566; }", STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    env.add_css_provider_for_screen(&screen, &app, STYLE_PROVIDER_PRIORITY_APPLICATION);
    assert_eq!(window.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0x11, 0x22, 0x33, 0xff));
    assert_eq!(button.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), RgbaPixel::new(0x44, 0x55, 0x66, 0xff));
}
