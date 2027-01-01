//! Native HexTk demonstration reproducing both reference galleries (Section headings and Label
//! decorations), plus Raised/Sunken label relief and a populated settings group.
//!
//! Capture headless PNGs at 100%, 150%, and 200%:
//!   cargo run --example labels_and_headings_gallery -- --capture-dir /tmp/hextk_labels

#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::label_decoration::{
    LABEL_DECORATION_COMPACT_GAP_PX, LabelAlignment, LabelDecoration, LabelDecorationStyle,
    LabelRuleStyle, SectionHeading,
};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::{STYLE_PROVIDER_PRIORITY_APPLICATION, StyleEnvironment};
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::theme::{StyleEngine, Theme};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::path::{Path, PathBuf};

const GALLERY_CSS: &str = "
label.gallery-caption {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 12px;
    font-weight: 400;
    color: #5a6373;
    background-color: transparent;
}
label.gallery-demo-label {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 15px;
    font-weight: 600;
    color: #2b3039;
    background-color: transparent;
}
label.gallery-relief-col {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 14px;
    font-weight: 700;
    color: #2b3039;
    background-color: transparent;
}
label.gallery-relief-item {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 13px;
    font-weight: 600;
    color: #2b3039;
    background-color: transparent;
}
";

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

fn attach_gallery_theme(win: &Window, theme: Theme) {
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _theme_binding = engine.bind_screen(&env, &screen);
    let app_css = CssProvider::new();
    app_css
        .load_from_data(GALLERY_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .expect("gallery CSS");
    let _app_binding =
        env.add_css_provider_for_screen(&screen, &app_css, STYLE_PROVIDER_PRIORITY_APPLICATION);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
}

fn new_gallery_window(title: &str) -> Window {
    let win = Window::new();
    win.set_title(Some(title)).expect("set title");
    let bar = win
        .install_base_header_bar(Some(title), true)
        .expect("install base header bar");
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
    .expect("sync controls");
    win
}

/// Builds Reference Gallery 1: Section headings (all 9 rows).
pub fn build_section_headings_gallery(theme: Theme) -> Window {
    let win = new_gallery_window("Section headings");
    let root = WidgetBox::new(BoxOrientation::Vertical, 22);
    let rw = root.widget();
    rw.set_margin_start(24);
    rw.set_margin_end(24);
    rw.set_margin_top(20);
    rw.set_margin_bottom(22);
    rw.set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

    let rows: [(&str, LabelDecoration, LabelRuleStyle, LabelAlignment, bool); 9] = [
        ("No decoration", LabelDecoration::None, LabelRuleStyle::Single, LabelAlignment::Start, false),
        ("Single line", LabelDecoration::Trailing, LabelRuleStyle::Single, LabelAlignment::Start, false),
        ("Sunken", LabelDecoration::Trailing, LabelRuleStyle::Sunken, LabelAlignment::Start, false),
        ("Raised", LabelDecoration::Trailing, LabelRuleStyle::Raised, LabelAlignment::Start, false),
        ("Double line", LabelDecoration::Trailing, LabelRuleStyle::Double, LabelAlignment::Start, false),
        ("Dotted", LabelDecoration::Trailing, LabelRuleStyle::Dotted, LabelAlignment::Start, false),
        ("Fading", LabelDecoration::Trailing, LabelRuleStyle::Fading, LabelAlignment::Start, false),
        ("Accent", LabelDecoration::Trailing, LabelRuleStyle::Accent, LabelAlignment::Start, false),
        ("Centered", LabelDecoration::BothSides, LabelRuleStyle::Single, LabelAlignment::Center, true),
    ];

    for (title, deco, style, align, lower_hi) in rows {
        let heading = SectionHeading::new(title);
        heading.set_decoration(deco);
        heading.set_rule_style(style);
        heading.set_alignment(align);
        heading.set_lower_highlight(lower_hi);
        let hw = heading.widget();
        hw.set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
        hw.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
        root.pack_start(heading.into_owned_widget(), false, true, 0)
            .unwrap();
    }

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    attach_gallery_theme(&win, theme);
    win
}

/// Builds Reference Gallery 2: Label decorations (all 9 placements).
pub fn build_label_decorations_gallery(theme: Theme) -> Window {
    let win = new_gallery_window("Label decorations");
    let root = WidgetBox::new(BoxOrientation::Vertical, 12);
    let rw = root.widget();
    rw.set_margin_start(24);
    rw.set_margin_end(24);
    rw.set_margin_top(18);
    rw.set_margin_bottom(20);
    rw.set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

    let rows: [(&str, LabelDecoration); 9] = [
        ("None", LabelDecoration::None),
        ("Left only", LabelDecoration::Left),
        ("Right only", LabelDecoration::Right),
        ("Both sides", LabelDecoration::BothSides),
        ("Above", LabelDecoration::Above),
        ("Below", LabelDecoration::Below),
        ("Above and\nbelow", LabelDecoration::AboveBelow),
        ("Rectangle", LabelDecoration::Rectangle),
        ("Inset caption", LabelDecoration::InsetCaption),
    ];

    let compact_style = LabelDecorationStyle {
        gap: Some(LABEL_DECORATION_COMPACT_GAP_PX),
        min_height: Some(36),
        ..LabelDecorationStyle::default()
    };

    for (caption, placement) in rows {
        let row = WidgetBox::new(BoxOrientation::Horizontal, 16);
        row.widget()
            .set_expand(WidgetLayoutAxis::Horizontal, true)
            .unwrap();
        row.widget()
            .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

        let left = Label::new(caption);
        left.set_xalign(0.0);
        left.widget().set_size_request(86, 36);
        left.widget()
            .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        let _ = left
            .widget()
            .get_style_context()
            .unwrap()
            .add_class("gallery-caption");

        let right = Label::new("Appearance");
        right.set_alignment(LabelAlignment::Center);
        right.set_decoration(placement);
        right.set_rule_style(LabelRuleStyle::Single);
        right.set_decoration_style(compact_style);
        right
            .widget()
            .set_expand(WidgetLayoutAxis::Horizontal, true)
            .unwrap();
        right
            .widget()
            .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
        right.widget().set_size_request(-1, 36);
        let _ = right
            .widget()
            .get_style_context()
            .unwrap()
            .add_class("gallery-demo-label");

        row.pack_start(OwnedWidget::new(left), false, false, 0)
            .unwrap();
        row.pack_start(OwnedWidget::new(right), true, true, 0)
            .unwrap();
        root.pack_start(OwnedWidget::new(row), false, true, 0)
            .unwrap();
    }

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    attach_gallery_theme(&win, theme);
    win
}

/// Builds Gallery 3: Raised vs Sunken Label Relief + Populated Settings Group.
pub fn build_relief_and_group_gallery(theme: Theme) -> Window {
    let win = new_gallery_window("Label relief");
    let root = WidgetBox::new(BoxOrientation::Vertical, 16);
    let rw = root.widget();
    rw.set_margin_start(24);
    rw.set_margin_end(24);
    rw.set_margin_top(18);
    rw.set_margin_bottom(20);

    let cols = WidgetBox::new(BoxOrientation::Horizontal, 20);
    cols.set_homogeneous(true).unwrap();
    cols.widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();

    let relief_style = LabelDecorationStyle {
        gap: Some(8.0),
        min_height: Some(32),
        vertical_padding: Some(6.0),
        ..LabelDecorationStyle::default()
    };

    for (title, rule_style) in [
        ("Raised", LabelRuleStyle::Raised),
        ("Sunken", LabelRuleStyle::Sunken),
    ] {
        let col = WidgetBox::new(BoxOrientation::Vertical, 10);
        col.widget()
            .set_expand(WidgetLayoutAxis::Horizontal, true)
            .unwrap();

        let header = Label::new(title);
        header.set_alignment(LabelAlignment::Center);
        let _ = header
            .widget()
            .get_style_context()
            .unwrap()
            .add_class("gallery-relief-col");
        col.pack_start(OwnedWidget::new(header), false, true, 0)
            .unwrap();

        for (text, deco) in [
            ("Left only", LabelDecoration::Left),
            ("Right only", LabelDecoration::Right),
            ("Both sides", LabelDecoration::BothSides),
            ("Above", LabelDecoration::Above),
            ("Below", LabelDecoration::Below),
            ("Above and below", LabelDecoration::AboveBelow),
            ("Rectangle", LabelDecoration::Rectangle),
            ("Inset caption", LabelDecoration::InsetCaption),
        ] {
            let lbl = Label::new(text);
            lbl.set_alignment(LabelAlignment::Center);
            lbl.set_decoration(deco);
            lbl.set_rule_style(rule_style);
            lbl.set_decoration_style(relief_style);
            lbl.widget()
                .set_expand(WidgetLayoutAxis::Horizontal, true)
                .unwrap();
            lbl.widget()
                .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
            let _ = lbl
                .widget()
                .get_style_context()
                .unwrap()
                .add_class("gallery-relief-item");
            col.pack_start(OwnedWidget::new(lbl), false, true, 0)
                .unwrap();
        }
        cols.pack_start(OwnedWidget::new(col), true, true, 0)
            .unwrap();
    }
    root.pack_start(OwnedWidget::new(cols), false, true, 0)
        .unwrap();

    let group_heading = SectionHeading::new("Appearance");
    group_heading.set_rule_style(LabelRuleStyle::Accent);
    group_heading
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();
    root.pack_start(group_heading.into_owned_widget(), false, true, 4)
        .unwrap();

    let opt1 = CheckButton::new("Enable subtle surface gradients");
    opt1.set_active(true).unwrap();
    opt1.widget()
        .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    let opt2 = CheckButton::new("Follow desktop accent color");
    opt2.set_active(true).unwrap();
    opt2.widget()
        .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    root.pack_start(OwnedWidget::new(opt1), false, false, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(opt2), false, false, 0)
        .unwrap();

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    attach_gallery_theme(&win, theme);
    win
}

fn save_png(dir: &Path, name: &str, surface: &CpuSurface) {
    let path = dir.join(format!("{name}.png"));
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(&path, png.bytes()).expect("write png");
    println!(
        "Saved {} ({}x{})",
        path.display(),
        surface.dimensions().width(),
        surface.dimensions().height()
    );
}

/// Compare the same rule styles at each physical alignment.
fn alignment_gallery(theme: Theme) -> Window {
    let win = new_gallery_window("Section heading alignment");
    let columns = WidgetBox::new(BoxOrientation::Horizontal, 32);
    columns.set_homogeneous(true).unwrap();
    let area = columns.widget();
    area.set_margin_start(24);
    area.set_margin_end(24);
    area.set_margin_top(16);
    area.set_margin_bottom(20);
    for (name, align) in [
        ("Left", LabelAlignment::Left),
        ("Center", LabelAlignment::Center),
        ("Right", LabelAlignment::Right),
    ] {
        let col = WidgetBox::new(BoxOrientation::Vertical, 12);
        let label = Label::new(name);
        label.set_alignment(LabelAlignment::Center);
        col.pack_start(OwnedWidget::new(label), false, true, 0).unwrap();
        for (title, style) in [
            ("Single", LabelRuleStyle::Single),
            ("Sunken", LabelRuleStyle::Sunken),
            ("Raised", LabelRuleStyle::Raised),
            ("Double", LabelRuleStyle::Double),
            ("Dotted", LabelRuleStyle::Dotted),
            ("Fading", LabelRuleStyle::Fading),
            ("Accent", LabelRuleStyle::Accent),
        ] {
            let h = SectionHeading::new(title);
            h.set_rule_style(style);
            h.set_alignment(align);
            h.widget().set_size_request(-1, 24);
            col.pack_start(h.into_owned_widget(), false, true, 0).unwrap();
        }
        for (title, decoration) in [
            ("Above and below", LabelDecoration::AboveBelow),
            ("Rectangle", LabelDecoration::Rectangle),
            ("Inset caption", LabelDecoration::InsetCaption),
        ] {
            let h = SectionHeading::new(title);
            h.set_decoration(decoration);
            h.set_alignment(align);
            col.pack_start(h.into_owned_widget(), false, true, 0).unwrap();
        }
        columns.pack_start(OwnedWidget::new(col), true, true, 0).unwrap();
    }
    win.set_child(Some(&OwnedWidget::new(columns))).unwrap();
    attach_gallery_theme(&win, theme);
    win
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let capture_dir = args
        .windows(2)
        .find(|w| w[0] == "--capture-dir")
        .map(|w| PathBuf::from(&w[1]));

    let dir = capture_dir.unwrap_or_else(|| PathBuf::from("target/labels_gallery"));
    std::fs::create_dir_all(&dir).expect("create output directory");

    for (tag, scale) in [
        ("100", ScaleFactor::new(1, 1).unwrap()),
        ("150", ScaleFactor::new(3, 2).unwrap()),
        ("200", ScaleFactor::new(2, 1).unwrap()),
    ] {
        let g1 = build_section_headings_gallery(Theme::light());
        let s1 = g1
            .render_offscreen_surface(460, 480, scale)
            .expect("render gallery 1");
        save_png(&dir, &format!("01_section_headings_{tag}"), &s1);

        let g2 = build_label_decorations_gallery(Theme::light());
        let s2 = g2
            .render_offscreen_surface(460, 560, scale)
            .expect("render gallery 2");
        save_png(&dir, &format!("02_label_decorations_{tag}"), &s2);
    }

    for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        hex_toolkit::theme::set_theme(theme.clone());
        let win = alignment_gallery(theme);
        for (suffix, n, d) in [("1", 1, 1), ("1.5", 3, 2), ("2", 2, 1)] {
            let image = win.render_offscreen_surface(810, 514, ScaleFactor::new(n, d).unwrap()).unwrap();
            save_png(&dir, &format!("alignment_{name}_{suffix}x"), &image);
        }
        win.widget().destroy();
    }
    hex_toolkit::theme::set_theme(Theme::light());
    let g3 = build_relief_and_group_gallery(Theme::light());
    let s3 = g3
        .render_offscreen_surface(560, 560, ScaleFactor::new(2, 1).unwrap())
        .expect("render gallery 3");
    save_png(&dir, "03_relief_and_settings_200", &s3);
}
