//! Native HexTk Classic Notebook demonstration ("Preferences").
//! Demonstrates the base Notebook widget with a raised selected paper tab seamlessly
//! joined into the page, slim upper accent rim, recessed inactive tabs, and shared
//! Classic Light / Classic Dark controls.

#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::combo_box::ComboBoxText;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::Notebook;
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant, set_theme};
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

fn build_profile_page() -> WidgetBox {
    let page = WidgetBox::new(BoxOrientation::Vertical, 0);
    page.widget().set_margin_top(26);
    page.widget().set_margin_bottom(24);
    page.widget().set_margin_start(30);
    page.widget().set_margin_end(30);

    let form = Grid::new();
    form.set_column_spacing(16);
    form.set_row_spacing(16);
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
    profile.widget().set_size_request(-1, 36);
    profile.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("profile hexpand");
    profile.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(profile), GridAttachment::new(1, 0, 1, 1).expect("att"))
        .expect("attach profile");

    let language = ComboBoxText::new().expect("language combo");
    for lang in ["English", "Português", "Español", "Deutsch"] {
        language.append_text(lang).expect("append language");
    }
    language.set_active(Some(0)).expect("active language");
    language.widget().set_size_request(-1, 36);
    language.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("lang hexpand");
    language.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(language), GridAttachment::new(1, 1, 1, 1).expect("att"))
        .expect("attach language");

    let radio_row = WidgetBox::new(BoxOrientation::Horizontal, 30);
    radio_row.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    radio_row.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
    let home = RadioButton::new("Home");
    let last = RadioButton::new_from("Last tab", &home).expect("last tab radio");
    home.set_active(true).expect("select home");
    radio_row.pack_start(OwnedWidget::new(home), false, false, 0).expect("pack home");
    radio_row.pack_start(OwnedWidget::new(last), false, false, 0).expect("pack last");
    form.attach_object(OwnedWidget::new(radio_row), GridAttachment::new(1, 2, 1, 1).expect("att"))
        .expect("attach radio row");

    let remember = CheckButton::new("Remember this choice");
    remember.set_active(true).expect("remember checked");
    remember.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("remember hexpand");
    remember.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    form.attach_object(OwnedWidget::new(remember), GridAttachment::new(1, 3, 1, 1).expect("att"))
        .expect("attach remember");

    page.pack_start(OwnedWidget::new(form), false, false, 0).expect("pack form");
    page
}

fn build_stub_page(heading: &str, body: &str) -> WidgetBox {
    let page = WidgetBox::new(BoxOrientation::Vertical, 10);
    page.widget().set_margin_top(26);
    page.widget().set_margin_bottom(24);
    page.widget().set_margin_start(30);
    page.widget().set_margin_end(30);
    let title = Label::new(heading);
    title.set_xalign(0.0);
    let desc = Label::new(body);
    desc.set_xalign(0.0);
    page.pack_start(OwnedWidget::new(title), false, false, 0).expect("pack title");
    page.pack_start(OwnedWidget::new(desc), false, false, 0).expect("pack desc");
    page
}

fn build_preferences_notebook(
    theme: Theme,
    selected_tab: usize,
    rtl: bool,
) -> (Window, StyleEngine) {
    set_theme(theme.clone());
    set_effect_settings(EffectSettings::full());
    let win = Window::new();
    win.set_title(Some("Preferences")).expect("title");
    let bar = win.install_base_header_bar(Some("Preferences"), true).expect("header bar");
    bar.synchronize_window_controls(
        HeaderBarDecorationContext {
            is_toplevel: true,
            sovereign: true,
            resizable: true,
            deletable: true,
            maximized: false,
            window_icon_available: false,
            application_menu_available: false,
            shell_shows_application_menu: false,
        },
        None,
    )
    .expect("controls");
    win.set_default_size(640, 480);

    let root = WidgetBox::new(BoxOrientation::Vertical, 16);
    root.widget().set_margin_top(18);
    root.widget().set_margin_bottom(18);
    root.widget().set_margin_start(22);
    root.widget().set_margin_end(22);

    let nb = Notebook::new();
    nb.widget().set_expand(WidgetLayoutAxis::Horizontal, true).expect("nb hexpand");
    nb.widget().set_expand(WidgetLayoutAxis::Vertical, true).expect("nb vexpand");
    nb.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    nb.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Fill);

    let pages = [
        ("General", build_stub_page("General preferences", "Configure startup behavior and workspace defaults.")),
        ("Profile", build_profile_page()),
        ("Display", build_stub_page("Display preferences", "Adjust scaling, typography, and motion settings.")),
        ("Advanced", build_stub_page("Advanced preferences", "Manage diagnostics, cache budgets, and storage.")),
    ];
    for (title, content) in pages {
        nb.append_page(&OwnedWidget::new(content), &OwnedWidget::new(Label::new(title)))
            .expect("append page");
    }
    root.pack_start(OwnedWidget::new(nb.clone()), true, true, 0).expect("pack notebook");

    let actions = WidgetBox::new(BoxOrientation::Horizontal, 12);
    actions.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End);
    let apply = Button::new("Apply");
    let cancel = Button::new("Cancel");
    apply.widget().set_size_request(116, 36);
    cancel.widget().set_size_request(116, 36);
    actions.pack_start(OwnedWidget::new(apply), false, false, 0).expect("pack apply");
    actions.pack_start(OwnedWidget::new(cancel), false, false, 0).expect("pack cancel");
    root.pack_start(OwnedWidget::new(actions), false, false, 0).expect("pack actions");

    win.set_child(Some(&OwnedWidget::new(root))).expect("set child");

    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    if rtl {
        set_direction_subtree(&OwnedWidget::new(win.clone()), WidgetLayoutDirection::RightToLeft);
    }
    win.widget().show_all().expect("show all");
    nb.set_current_page(selected_tab as i32).expect("select tab");
    (win, engine)
}

fn save_png(surface: &CpuSurface, path: &Path) {
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(path, png.bytes()).expect("write png");
}

fn capture_variant(dir: &Path, name: &str, variant: ThemeVariant, scale: ScaleFactor, tab: usize, rtl: bool) {
    let (win, _engine) = build_preferences_notebook(Theme::for_variant(variant), tab, rtl);
    let surface = win.render_offscreen_surface(640, 480, scale).expect("render");
    let out = dir.join(name);
    save_png(&surface, &out);
    println!("Wrote {} ({}x{})", out.display(), surface.dimensions().width(), surface.dimensions().height());
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--capture") {
        let dir = PathBuf::from(args.get(pos + 1).expect("capture dir"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        capture_variant(&dir, "notebook_light_1x.png", ThemeVariant::Light, ScaleFactor::new(1, 1).unwrap(), 1, false);
        capture_variant(&dir, "notebook_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), 1, false);
        capture_variant(&dir, "notebook_dark_1x.png", ThemeVariant::Dark, ScaleFactor::new(1, 1).unwrap(), 1, false);
        capture_variant(&dir, "notebook_dark_2x.png", ThemeVariant::Dark, ScaleFactor::new(2, 1).unwrap(), 1, false);
        capture_variant(&dir, "notebook_first_tab_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), 0, false);
        capture_variant(&dir, "notebook_rtl_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), 1, true);
        return;
    }
    let dir = std::env::temp_dir().join("hextk-notebook-gallery");
    std::fs::create_dir_all(&dir).expect("mkdir");
    capture_variant(&dir, "notebook_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), 1, false);
}
