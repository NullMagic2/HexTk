//! Module: hex_toolkit.examples.preferences_spacing_gallery
//! Purpose: Native HexTk Preferences dialog demonstrating stock CheckButton and RadioButton
//! start-aligned captions, 8 px indicator-to-caption gap, 30 px horizontal radio spacing,
//! and 16 px end-aligned form label-to-field spacing without any app-level spacing overrides.
//! Created: 2026-12-27
//! Architecture: Uses a measured Grid form layout and stock Theme::light() / Theme::dark()
//! styling with zero spacing.css or manual set_xalign(0.0) workarounds on checks or radios.

#![deny(unsafe_code)]

use hex_toolkit::HSeparator;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::combo_box::ComboBoxText;
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::path::{Path, PathBuf};

fn bind_subtree(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) {
    if let Ok(ctx) = obj.widget_state().get_style_context() {
        ctx.set_screen(Some(screen), Some(env));
    }
    if let Ok(children) = obj.all_children() {
        for child in children {
            bind_subtree(&child, screen, env);
        }
    }
}

fn set_direction_subtree(obj: &OwnedWidget, dir: WidgetLayoutDirection) {
    let _ = obj.widget_state().set_direction(Some(dir));
    if let Ok(children) = obj.all_children() {
        for child in children {
            set_direction_subtree(&child, dir);
        }
    }
}

fn attach_stock_theme(win: &Window, theme: Theme) -> StyleEngine {
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _theme_binding = engine.bind_screen(&env, &screen);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    engine
}

fn new_decorated_window(title: &str) -> Window {
    let win = Window::new();
    win.set_title(Some(title)).expect("title");
    let bar = win.install_base_header_bar(Some(title), true).expect("header bar");
    bar.synchronize_window_controls(
        HeaderBarDecorationContext {
            is_toplevel: true,
            sovereign: true,
            resizable: false,
            deletable: true,
            maximized: false,
            window_icon_available: false,
            application_menu_available: false,
            shell_shows_application_menu: false,
        },
        None,
    )
    .expect("controls");
    win
}

fn build_preferences_window(
    theme: Theme,
    toggled: bool,
    rtl: bool,
) -> (Window, StyleEngine) {
    let win = new_decorated_window("Preferences");
    win.set_default_size(504, 376);

    let root = WidgetBox::new(BoxOrientation::Vertical, 0);
    root.widget().set_margin_top(22);
    root.widget().set_margin_bottom(20);
    root.widget().set_margin_start(26);
    root.widget().set_margin_end(26);

    let form = Grid::new();
    form.set_column_spacing(16);
    form.set_row_spacing(14);
    form.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("form hexpand");
    form.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    for (row, title) in ["Profile name", "Language", "Start page"].iter().enumerate() {
        let lbl = Label::new(*title);
        lbl.set_xalign(1.0);
        lbl.set_yalign(0.5);
        lbl.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
        lbl.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        form.attach_object(OwnedWidget::new(lbl), GridAttachment::new(0, row as i32, 1, 1).expect("att"))
            .expect("attach form label");
    }

    let profile = Entry::new("Alex").expect("profile entry");
    profile.widget().set_size_request(-1, 38);
    profile.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("profile hexpand");
    profile.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(profile), GridAttachment::new(1, 0, 1, 1).expect("att"))
        .expect("attach profile");

    let language = ComboBoxText::new().expect("language combo");
    for lang in ["English", "Português", "Español", "Ελληνικά"] {
        language.append_text(lang).expect("append language");
    }
    language.set_active(Some(0)).expect("active language");
    language.widget().set_size_request(-1, 38);
    language.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("lang hexpand");
    language.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(language), GridAttachment::new(1, 1, 1, 1).expect("att"))
        .expect("attach language");

    // Stock RadioButtons: no manual set_xalign(0.0), natural widths with 30 px gap.
    let radio_row = WidgetBox::new(BoxOrientation::Horizontal, 30);
    radio_row.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    radio_row.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
    let home = RadioButton::new("Home");
    let last = RadioButton::new_from("Last tab", &home).expect("last tab radio");
    home.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    last.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    if toggled {
        last.set_active(true).expect("select last tab");
    } else {
        home.set_active(true).expect("select home");
    }
    radio_row.pack_start(OwnedWidget::new(home), false, false, 0).expect("pack home");
    radio_row.pack_start(OwnedWidget::new(last), false, false, 0).expect("pack last");
    form.attach_object(OwnedWidget::new(radio_row), GridAttachment::new(1, 2, 1, 1).expect("att"))
        .expect("attach radio row");

    // Stock CheckButton: expands across field column while caption stays 8 px from check square.
    let remember = CheckButton::new("Remember this choice");
    remember.set_active(!toggled).expect("remember state");
    remember.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("remember hexpand");
    remember.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(remember), GridAttachment::new(1, 3, 1, 1).expect("att"))
        .expect("attach remember");

    root.pack_start(OwnedWidget::new(form), false, false, 0).expect("pack form");

    let divider = HSeparator::new();
    divider.widget().set_margin_top(22);
    divider.widget().set_margin_bottom(20);
    divider.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("sep hexpand");
    divider.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    root.pack_start(OwnedWidget::new(divider), false, false, 0).expect("pack divider");

    let actions = WidgetBox::new(BoxOrientation::Horizontal, 10);
    actions.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
    // Keep Cancel on the physical right even when the form is mirrored.
    let captions = if rtl { ["Cancel", "Apply"] } else { ["Apply", "Cancel"] };
    for caption in captions {
        let btn = Button::new(caption);
        btn.widget().set_size_request(114, 38);
        actions.pack_start(OwnedWidget::new(btn), false, false, 0).expect("pack action");
    }
    root.pack_start(OwnedWidget::new(actions), false, false, 0).expect("pack actions");

    win.set_child(Some(&OwnedWidget::new(root))).expect("set window child");
    if rtl {
        set_direction_subtree(&OwnedWidget::new(win.clone()), WidgetLayoutDirection::RightToLeft);
    }
    let engine = attach_stock_theme(&win, theme);
    win.widget().show_all().expect("show all");
    (win, engine)
}

fn save_png(surface: &CpuSurface, path: &Path) {
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("png");
    std::fs::write(path, png.bytes()).expect("write png");
}

fn capture_all(dir: &Path) {
    std::fs::create_dir_all(dir).expect("mkdir");
    for (name, theme, toggled, rtl, scale) in [
        ("preferences_light_100.png", Theme::light(), false, false, ScaleFactor::new(1, 1).expect("1x")),
        ("preferences_light_150.png", Theme::light(), false, false, ScaleFactor::new(3, 2).expect("1.5x")),
        ("preferences_light_200.png", Theme::light(), false, false, ScaleFactor::new(2, 1).expect("2x")),
        ("preferences_dark_100.png", Theme::dark(), false, false, ScaleFactor::new(1, 1).expect("1x")),
        ("preferences_dark_200.png", Theme::dark(), false, false, ScaleFactor::new(2, 1).expect("2x")),
        ("preferences_toggled_200.png", Theme::light(), true, false, ScaleFactor::new(2, 1).expect("2x")),
        ("preferences_rtl_200.png", Theme::light(), false, true, ScaleFactor::new(2, 1).expect("2x")),
    ] {
        hex_toolkit::theme::set_theme(theme.clone());
        let (win, _eng) = build_preferences_window(theme, toggled, rtl);
        let surf = win.render_offscreen_surface(504, 376, scale).expect("render");
        save_png(&surf, &dir.join(name));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut capture_dir: Option<PathBuf> = None;
    let mut dark = false;
    while let Some(arg) = args.next() {
        if arg == "--capture-dir" {
            capture_dir = args.next().map(PathBuf::from);
        } else if arg == "--dark" {
            dark = true;
        }
    }
    if let Some(dir) = capture_dir {
        capture_all(&dir);
        println!("Captured Preferences spacing screenshots to {}", dir.display());
        return;
    }
    let theme = if dark { Theme::dark() } else { Theme::light() };
    let variant_name = if theme.variant == ThemeVariant::Dark { "Dark" } else { "Light" };
    hex_toolkit::theme::set_theme(theme.clone());
    let (win, _eng) = build_preferences_window(theme, false, false);
    let surf = win
        .render_offscreen_surface(504, 376, ScaleFactor::new(2, 1).expect("2x"))
        .expect("render");
    println!(
        "Rendered Classic {variant_name} Preferences window ({}x{} px). Pass --capture-dir <DIR> to save PNGs.",
        surf.dimensions().width(),
        surf.dimensions().height()
    );
}
