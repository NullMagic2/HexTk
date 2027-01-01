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
    // Keep the language names in their native Latin text direction.
    if obj.downcast_ref::<ComboBoxText>().is_some() { return; }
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

fn capture_about(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::{AboutDialog, AboutDialogStyle, image::load_image_file_pixels, png::PngDecodeOptions};
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/assets");
    let stamp = load_image_file_pixels(&assets.join("field-stamp.png"), PngDecodeOptions::pixbuf())?;
    let journal = load_image_file_pixels(&assets.join("field-notes.png"), PngDecodeOptions::pixbuf())?;
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    for (theme, mode) in [(Theme::light(), "light"), (Theme::dark(), "dark")] {
        set_theme(theme.clone());
        set_effect_settings(EffectSettings::full());
        let engine = StyleEngine::new(theme);
        for (style, name, pixels, w, h) in [
            (AboutDialogStyle::Tabs, "tabs", &stamp, 500, 352),
            (AboutDialogStyle::Buttons, "buttons", &journal, 390, 436),
        ] {
            let about = AboutDialog::new()?;
            about.set_style(style)?;
            about.set_program_name(Some("Field notes"))?;
            about.set_version(Some("Version 1.4.0"))?;
            about.set_comments(Some("A journal for walks and sketches."))?;
            about.set_website_label(Some("Project website"))?;
            about.set_website(Some("https://example.org"))?;
            about.set_copyright(Some("© 2026 Field notes contributors"))?;
            about.set_authors(Some(&["Field notes contributors"]))?;
            about.set_artists(Some(&["Field notes illustration team"]))?;
            about.set_wrap_license(true)?;
            about.set_license(Some("Field notes\n\nThis example demonstrates a custom license page in HexTk."))?;
            about.set_logo(Some(pixels.clone()))?;
            let win = about.window();
            let env = win.environment().style_environment();
            let _binding = engine.bind_screen(&env, &screen);
            bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
            win.widget().show_all()?;
            for page in ["main","credits","license"] {
                about.content().unwrap().stack.set_visible_child_name(page)?;
                for scale in 1..=2 {
                    let surface = win.render_offscreen_surface(w, h, ScaleFactor::new(scale, 1)?)?;
                    let file = format!("about_{name}_{page}_{mode}_{scale}x.png");
                    save_png(&surface, &dir.join(file));
                }
            }
            win.widget().destroy();
        }
    }
    Ok(())
}

fn capture_assistant(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::{Assistant, AssistantLayout, AssistantSidebarStyle, entry::EntryIconPosition, svg::SvgDocument};
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    let folder = SvgDocument::parse(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 -3 26 26">
        <path d="M1 4H8L10 6H19V17H1Z" fill="#E4A731" stroke="#96671B"/>
        <rect x="1" y="7" width="18" height="10" rx="1" fill="#FFDC87" stroke="#B48228"/>
    </svg>"##)?.render(26,26,None)?;
    let folder = std::sync::Arc::new(folder);
    for (theme, mode) in [(Theme::light(), "light"), (Theme::dark(), "dark")] {
        set_theme(theme.clone());
        set_effect_settings(EffectSettings::full());
        let engine = StyleEngine::new(theme);
        let wizard = Assistant::new()?;
        let win = wizard.window();
        win.set_title(Some("Import notes"))?;
        let form = WidgetBox::new(BoxOrientation::Vertical, 12);
        let prompt = Label::new("Where should your notes be saved?");
        prompt.set_xalign(0.);
        prompt.widget().set_no_show_all(true)?;
        prompt.widget().set_visible(true)?;
        form.pack_start(OwnedWidget::new(prompt.clone()), false, true, 0)?;
        let caption = Label::new("");
        caption.set_markup("<b>Folder</b>")?;
        caption.set_xalign(0.);
        caption.widget().set_margin_top(5);
        form.pack_start(OwnedWidget::new(caption), false, true, 0)?;
        let row = WidgetBox::new(BoxOrientation::Horizontal, 8);
        let path = Entry::new("Documents / Field notes")?;
        path.set_icon_from_pixbuf(EntryIconPosition::Primary, Some(folder.clone()));
        path.set_width_chars(16);
        row.pack_start(OwnedWidget::new(path), true, true, 0)?;
        let browse = Button::new("Browse…");
        browse.widget().set_size_request(90, 36);
        row.pack_start(OwnedWidget::new(browse), false, true, 0)?;
        form.pack_start(OwnedWidget::new(row), false, true, 0)?;
        let keep = CheckButton::new("Keep the original folder structure");
        keep.set_active(true)?;
        form.pack_start(OwnedWidget::new(keep), false, true, 0)?;
        for title in ["Source", "Destination", "Options", "Review"] {
            let page = if title == "Destination" { OwnedWidget::new(form.clone()) } else { OwnedWidget::new(Label::new(title)) };
            let id = wizard.append_page(&page)?;
            wizard.set_page_title(id, Some(title))?;
            if title == "Destination" { wizard.set_page_heading(id, Some("Choose a destination"))?; }
            wizard.set_page_complete(id, true)?;
        }
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, &screen);
        bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
        win.widget().show_all()?;
        wizard.set_current_page(0)?;
        wizard.next_page()?;
        for name in ["fade", "divider", "banner"] {
            if name == "divider" { wizard.set_sidebar_style(AssistantSidebarStyle::Divider)?; }
            let (w, h) = if name == "banner" {
                wizard.set_layout(AssistantLayout::Banner)?;
                prompt.widget().set_visible(false)?;
                (520, 450)
            } else { (610, 400) };
            for scale in 1..=2 {
                let surface = win.render_offscreen_surface(w, h, ScaleFactor::new(scale, 1)?)?;
                save_png(&surface, &dir.join(format!("assistant_{name}_{mode}_{scale}x.png")));
            }
        }
        win.widget().destroy();
    }
    Ok(())
}

fn capture_shortcuts(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::{AcceleratorLabelStyle, ShortcutsWindow,
        accelerator::{AcceleratorPolicy, ShortcutsGroup, ShortcutsSection, ShortcutsShortcut}};
    let display = GdkDisplay::new(":99")?;
    let screen = GdkScreen::new(&display, 0, ":99.0")?;
    for (theme, mode) in [(Theme::light(), "light"), (Theme::dark(), "dark")] {
        set_theme(theme.clone());
        let engine = StyleEngine::new(theme);
        let policy = AcceleratorPolicy::default();
        let shortcuts = ShortcutsWindow::new_attached(policy.clone(), || 0)?;
        let section = ShortcutsSection::new(Some("editor"), "Editor")?;
        for (name, actions) in [
            ("File", [("<Control>n", "New"), ("<Control>o", "Open"), ("<Control>s", "Save")]),
            ("Navigation", [("<Control>f", "Find"), ("F3", "Find next"), ("<Control>g", "Go to line")]),
            ("Editing", [("<Control>x", "Cut"), ("<Control>c", "Copy"), ("<Control>v", "Paste")]),
            ("View", [("<Control>0", "Reset zoom"), ("F11", "Full screen"), ("<Control>b", "Sidebar")]),
        ] {
            let group = ShortcutsGroup::new(name)?;
            for (accel, title) in actions {
                group.add(&ShortcutsShortcut::new(Some(accel), title, policy.clone())?)?;
            }
            section.add(&group)?;
        }
        shortcuts.add_section(&section)?;
        let win = shortcuts.window();
        let env = win.environment().style_environment();
        let _binding = engine.bind_screen(&env, &screen);
        bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
        win.widget().show_all()?;
        for (style, name) in [
            (AcceleratorLabelStyle::Segmented, "segmented"),
            (AcceleratorLabelStyle::AccentKey, "accent"),
            (AcceleratorLabelStyle::Hidden, "hidden"),
        ] {
            shortcuts.set_style(style)?;
            for scale in 1..=2 {
                let surface = win.render_offscreen_surface(540, 410, ScaleFactor::new(scale, 1)?)?;
                save_png(&surface, &dir.join(format!("shortcuts_{name}_{mode}_{scale}x.png")));
            }
        }
        win.widget().destroy();
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--shortcuts") {
        let dir = PathBuf::from(args.get(pos + 1).expect("capture dir"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        capture_shortcuts(&dir).expect("ShortcutsWindow gallery");
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--assistant") {
        let dir = PathBuf::from(args.get(pos + 1).expect("capture dir"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        capture_assistant(&dir).expect("Assistant gallery");
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--about") {
        let dir = PathBuf::from(args.get(pos + 1).expect("capture dir"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        capture_about(&dir).expect("AboutDialog gallery");
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--capture") {
        let dir = PathBuf::from(args.get(pos + 1).expect("capture dir"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        capture_variant(&dir, "notebook_light_1x.png", ThemeVariant::Light, ScaleFactor::new(1, 1).unwrap(), 1, false);
        capture_variant(&dir, "notebook_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), 1, false);
        capture_variant(&dir, "notebook_dark_1x.png", ThemeVariant::Dark, ScaleFactor::new(1, 1).unwrap(), 1, false);
        capture_variant(&dir, "notebook_dark_2x.png", ThemeVariant::Dark, ScaleFactor::new(2, 1).unwrap(), 1, false);
        capture_variant(&dir, "notebook_first_tab_light_1x.png", ThemeVariant::Light, ScaleFactor::new(1, 1).unwrap(), 0, false);
        capture_variant(&dir, "notebook_first_tab_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), 0, false);
        capture_variant(&dir, "notebook_rtl_light_1x.png", ThemeVariant::Light, ScaleFactor::new(1, 1).unwrap(), 1, true);
        capture_variant(&dir, "notebook_rtl_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), 1, true);
        return;
    }
    let dir = std::env::temp_dir().join("hextk-notebook-gallery");
    std::fs::create_dir_all(&dir).expect("mkdir");
    capture_variant(&dir, "notebook_light_2x.png", ThemeVariant::Light, ScaleFactor::new(2, 1).unwrap(), 1, false);
}
