//! Module: hex_toolkit.examples.classic_widgets_gallery
//! Purpose: Native HexTk Classic demonstration gallery reproducing Frames, Radio Boxes, and
//! Combo Boxes (Standard, Editable, With icon, Disabled, and Native Popup) across wide and narrow
//! layouts at 100%, 150%, and 200% scale.
//! Created: 2026-12-26
//! Architecture: Composes Window, SectionHeading, Frame, RadioBox, ComboBoxText, Grid, and
//! WidgetBox with live interactive wiring between radio groups and surrounding frames.

#![deny(unsafe_code)]

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::combo_box::{ComboBoxText, ComboIcon};
use hex_toolkit::css::CssProvider;
use hex_toolkit::frame::{Frame, FrameRelief};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::label_decoration::{LabelAlignment, LabelDecoration, LabelRuleStyle, SectionHeading};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::radio_box::RadioBox;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::{STYLE_PROVIDER_PRIORITY_APPLICATION, StyleEnvironment};
use hex_toolkit::surface::CpuSurface;
use hex_toolkit::theme::{StyleEngine, Theme, ThemeVariant, set_theme};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::path::{Path, PathBuf};

const GALLERY_CSS: &str = "
label.combo-field-label {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 13px;
    font-weight: 400;
    color: #282b31;
    background-color: transparent;
}
label.combo-field-label.dim {
    color: #818997;
}
label.frame-sample-label {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 14px;
    font-weight: 400;
    color: #282b31;
    background-color: transparent;
}
label.check-count {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 13px;
    font-weight: 400;
    color: #515f71;
    background-color: transparent;
}
checkbutton.master-check label {
    font-weight: 500;
}
";

const GALLERY_DARK_CSS: &str = "
label.combo-field-label {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 13px;
    font-weight: 400;
    color: #d8dee9;
    background-color: transparent;
}
label.combo-field-label.dim {
    color: #6c7488;
}
label.frame-sample-label {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 14px;
    font-weight: 400;
    color: #eaecf2;
    background-color: transparent;
}
label.check-count {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 13px;
    font-weight: 400;
    color: #9aa4b8;
    background-color: transparent;
}
checkbutton.master-check label {
    font-weight: 500;
}
";

/// Live widget handles returned by build_classic_gallery for interactive testing and capture.
pub struct ClassicGallery {
    pub window: Window,
    pub sample_frames: [Frame; 4],
    pub style_group: RadioBox,
    pub position_group: RadioBox,
    pub standard_combo: ComboBoxText,
    pub editable_combo: ComboBoxText,
    pub icon_combo: ComboBoxText,
    pub disabled_combo: ComboBoxText,
    pub style_engine: StyleEngine,
}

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

fn attach_gallery_theme(win: &Window, theme: Theme) -> StyleEngine {
    let is_dark = theme.variant == ThemeVariant::Dark;
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _theme_binding = engine.bind_screen(&env, &screen);
    let app_css = CssProvider::new();
    let sheet = if is_dark { GALLERY_DARK_CSS } else { GALLERY_CSS };
    app_css
        .load_from_data(sheet, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .expect("gallery CSS");
    let _app_binding =
        env.add_css_provider_for_screen(&screen, &app_css, STYLE_PROVIDER_PRIORITY_APPLICATION);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    engine
}

fn new_classic_window(title: &str) -> Window {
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

fn section_heading(title: &str) -> SectionHeading {
    let heading = SectionHeading::new(title);
    heading.set_decoration(LabelDecoration::Trailing);
    heading.set_rule_style(LabelRuleStyle::Single);
    heading.set_alignment(LabelAlignment::Start);
    heading.set_lower_highlight(true);
    let hw = heading.widget();
    hw.set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    hw.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    heading
}

fn combo_field_cell(title: &str, combo: &ComboBoxText, dim_label: bool) -> WidgetBox {
    let cell = WidgetBox::new(BoxOrientation::Vertical, 6);
    cell.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    cell.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    let lbl = Label::new(title);
    lbl.set_xalign(0.0);
    if let Ok(ctx) = lbl.widget().get_style_context() {
        let _ = ctx.add_class("combo-field-label");
        if dim_label {
            let _ = ctx.add_class("dim");
        }
    }
    cell.pack_start(OwnedWidget::new(lbl), false, true, 0).unwrap();
    combo.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    combo.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    cell.pack_start(OwnedWidget::new(combo.clone()), false, true, 0).unwrap();
    cell
}

/// Builds the HexTk Classic gallery in wide (desktop) or narrow (compact) responsive layout.
pub fn build_classic_gallery(theme: Theme, narrow: bool) -> ClassicGallery {
    let win = new_classic_window("HexTk Classic");
    let root = WidgetBox::new(BoxOrientation::Vertical, if narrow { 18 } else { 20 });
    let rw = root.widget();
    let pad_h = if narrow { 15 } else { 28 };
    rw.set_margin_start(pad_h);
    rw.set_margin_end(pad_h);
    rw.set_margin_top(if narrow { 16 } else { 20 });
    rw.set_margin_bottom(if narrow { 20 } else { 24 });
    rw.set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

    // Section 1: Frames (4 fixed samples: Outline, Raised, Sunken, Etched).
    let frames_sec = WidgetBox::new(BoxOrientation::Vertical, 12);
    frames_sec.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    frames_sec.pack_start(section_heading("Frames").into_owned_widget(), false, true, 0).unwrap();

    let frames_grid = Grid::new();
    frames_grid.set_column_homogeneous(true);
    frames_grid.set_row_homogeneous(true);
    frames_grid.set_column_spacing(if narrow { 12 } else { 14 });
    frames_grid.set_row_spacing(12);
    frames_grid.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    frames_grid.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    let defs = [
        ("Outline", FrameRelief::Outline),
        ("Raised", FrameRelief::Raised),
        ("Sunken", FrameRelief::Sunken),
        ("Etched", FrameRelief::Etched),
    ];
    let mut sample_vec = Vec::with_capacity(4);
    for (idx, (name, relief)) in defs.into_iter().enumerate() {
        let frame = Frame::new(None).unwrap();
        frame.set_relief(relief).unwrap();
        frame.set_padding(12, 10).unwrap();
        frame.widget().set_size_request(-1, if narrow { 42 } else { 58 });
        frame.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
        frame.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
        let lbl = Label::new(name);
        lbl.set_alignment(LabelAlignment::Center);
        lbl.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        lbl.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        if let Ok(ctx) = lbl.widget().get_style_context() {
            let _ = ctx.add_class("frame-sample-label");
        }
        frame.set_content(Some(OwnedWidget::new(lbl))).unwrap();
        let (col, row) = if narrow { ((idx % 2) as i32, (idx / 2) as i32) } else { (idx as i32, 0) };
        frames_grid
            .attach_object(OwnedWidget::new(frame.clone()), GridAttachment::new(col, row, 1, 1).unwrap())
            .unwrap();
        sample_vec.push(frame);
    }
    let sample_frames: [Frame; 4] = sample_vec.try_into().ok().expect("four sample frames");
    frames_sec.pack_start(OwnedWidget::new(frames_grid), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(frames_sec), false, true, 0).unwrap();

    // Section 2: Radio boxes (Frame style + Caption position updating both containers live).
    let radio_sec = WidgetBox::new(BoxOrientation::Vertical, 12);
    radio_sec.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    radio_sec.pack_start(section_heading("Radio boxes").into_owned_widget(), false, true, 0).unwrap();

    let style_group = RadioBox::new(Some("Frame style")).unwrap();
    style_group.add("Outline").unwrap();
    style_group.add("Raised").unwrap();
    style_group.add("Sunken").unwrap();
    style_group.add("Etched").unwrap();
    style_group.set_selected(0).unwrap();

    let position_group = RadioBox::new(Some("Caption position")).unwrap();
    position_group.add("Left").unwrap();
    position_group.add("Center").unwrap();
    position_group.add("Right").unwrap();
    position_group.add_disabled("Automatic").unwrap();
    position_group.set_selected(0).unwrap();

    if narrow {
        style_group.set_columns(2).unwrap();
        style_group.set_padding(12, 8).unwrap();
        position_group.set_columns(2).unwrap();
        position_group.set_padding(12, 8).unwrap();
    }

    let sg_ref = style_group.clone();
    let pg_ref = position_group.clone();
    style_group.connect_changed(move |sel| {
        let relief = match sel {
            Some(0) => FrameRelief::Outline,
            Some(1) => FrameRelief::Raised,
            Some(2) => FrameRelief::Sunken,
            Some(3) => FrameRelief::Etched,
            _ => FrameRelief::Outline,
        };
        let _ = sg_ref.set_relief(relief);
        let _ = pg_ref.set_relief(relief);
    });

    let sg_pos = style_group.clone();
    let pg_pos = position_group.clone();
    position_group.connect_changed(move |sel| {
        let align = match sel {
            Some(0) => LabelAlignment::Start,
            Some(1) => LabelAlignment::Center,
            Some(2) => LabelAlignment::End,
            _ => LabelAlignment::Start,
        };
        sg_pos.set_caption_alignment(align);
        pg_pos.set_caption_alignment(align);
    });

    let radio_grid = Grid::new();
    radio_grid.set_column_homogeneous(true);
    radio_grid.set_column_spacing(20);
    radio_grid.set_row_spacing(14);
    radio_grid.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    radio_grid.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    style_group.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    position_group.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    if narrow {
        radio_grid.attach_object(OwnedWidget::new(style_group.clone()), GridAttachment::new(0, 0, 1, 1).unwrap()).unwrap();
        radio_grid.attach_object(OwnedWidget::new(position_group.clone()), GridAttachment::new(0, 1, 1, 1).unwrap()).unwrap();
    } else {
        radio_grid.attach_object(OwnedWidget::new(style_group.clone()), GridAttachment::new(0, 0, 1, 1).unwrap()).unwrap();
        radio_grid.attach_object(OwnedWidget::new(position_group.clone()), GridAttachment::new(1, 0, 1, 1).unwrap()).unwrap();
    }
    radio_sec.pack_start(OwnedWidget::new(radio_grid), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(radio_sec), false, true, 0).unwrap();

    // Section 3: Combo boxes (Standard, Editable, With icon, Disabled).
    let combo_sec = WidgetBox::new(BoxOrientation::Vertical, 12);
    combo_sec.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    combo_sec.pack_start(section_heading("Combo boxes").into_owned_widget(), false, true, 0).unwrap();

    let standard_combo = ComboBoxText::new().unwrap();
    for item in ["Name", "Date modified", "Type", "Size"] {
        standard_combo.append_text(item).unwrap();
    }
    standard_combo.set_active(Some(0)).unwrap();

    let editable_combo = ComboBoxText::new_with_entry().unwrap();
    for zoom in ["75%", "100%", "125%", "150%", "200%"] {
        editable_combo.append_text(zoom).unwrap();
    }
    editable_combo.set_active(Some(1)).unwrap();

    let icon_combo = ComboBoxText::new().unwrap();
    icon_combo.append_with_icon(Some("documents"), "Documents", ComboIcon::folder_gold()).unwrap();
    icon_combo.append_with_icon(Some("desktop"), "Desktop", ComboIcon::folder_azure()).unwrap();
    icon_combo.append_with_icon(Some("downloads"), "Downloads", ComboIcon::folder_mint()).unwrap();
    icon_combo.append_with_icon(Some("pictures"), "Pictures", ComboIcon::folder_lilac()).unwrap();
    icon_combo.set_active(Some(0)).unwrap();

    let disabled_combo = ComboBoxText::new().unwrap();
    disabled_combo.append_text("Automatic").unwrap();
    disabled_combo.set_active(Some(0)).unwrap();
    disabled_combo.widget().set_sensitive(false).unwrap();

    let combo_grid = Grid::new();
    combo_grid.set_column_homogeneous(true);
    combo_grid.set_column_spacing(20);
    combo_grid.set_row_spacing(14);
    combo_grid.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    combo_grid.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    let cells = [
        combo_field_cell("Standard", &standard_combo, false),
        combo_field_cell("Editable", &editable_combo, false),
        combo_field_cell("With icon", &icon_combo, false),
        combo_field_cell("Disabled", &disabled_combo, true),
    ];
    for (idx, cell) in cells.into_iter().enumerate() {
        let (col, row) = if narrow { (0, idx as i32) } else { ((idx % 2) as i32, (idx / 2) as i32) };
        combo_grid.attach_object(OwnedWidget::new(cell), GridAttachment::new(col, row, 1, 1).unwrap()).unwrap();
    }
    combo_sec.pack_start(OwnedWidget::new(combo_grid), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(combo_sec), false, true, 0).unwrap();

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let style_engine = attach_gallery_theme(&win, theme);
    ClassicGallery {
        window: win,
        sample_frames,
        style_group,
        position_group,
        standard_combo,
        editable_combo,
        icon_combo,
        disabled_combo,
        style_engine,
    }
}

/// Live handles for the Check buttons reference gallery.
pub struct CheckButtonsGallery {
    pub window: Window,
    pub select_all: CheckButton,
    pub folders: [CheckButton; 3],
    pub style_engine: StyleEngine,
}

/// Builds the Check buttons gallery matching 01-regular.png, 02-selected.png, and 03-narrow.png.
pub fn build_check_buttons_gallery(theme: Theme, narrow: bool) -> CheckButtonsGallery {
    let win = new_classic_window("Check buttons");
    let root = WidgetBox::new(BoxOrientation::Vertical, if narrow { 18 } else { 22 });
    let pad_h = if narrow { 18 } else { 28 };
    root.widget().set_margin_start(pad_h);
    root.widget().set_margin_end(pad_h);
    root.widget().set_margin_top(if narrow { 16 } else { 20 });
    root.widget().set_margin_bottom(if narrow { 20 } else { 24 });
    root.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

    // Top pair: Enabled column + Disabled column (unchecked, checked, mixed).
    let pair = Grid::new();
    pair.set_column_homogeneous(true);
    pair.set_column_spacing(if narrow { 15 } else { 34 });
    pair.set_row_spacing(14);
    pair.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    pair.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    for (col_idx, (title, enabled)) in [("Enabled", true), ("Disabled", false)].into_iter().enumerate() {
        let col = WidgetBox::new(BoxOrientation::Vertical, 4);
        col.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
        col.pack_start(section_heading(title).into_owned_widget(), false, true, 4).unwrap();

        let c_empty = CheckButton::new("Show hidden files");
        let c_checked = CheckButton::new("Show thumbnails");
        c_checked.set_active(true).unwrap();
        let c_mixed = CheckButton::new("Include subfolders");
        c_mixed.set_inconsistent(true).unwrap();

        for cb in [&c_empty, &c_checked, &c_mixed] {
            cb.widget().set_sensitive(enabled).unwrap();
            cb.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
            col.pack_start(OwnedWidget::new(cb.clone()), false, false, 0).unwrap();
        }
        let (c, r) = if narrow { (0, col_idx as i32) } else { (col_idx as i32, 0) };
        pair.attach_object(OwnedWidget::new(col), GridAttachment::new(c, r, 1, 1).unwrap()).unwrap();
    }
    root.pack_start(OwnedWidget::new(pair), false, true, 0).unwrap();

    // Folder selection section with tri-state Select all + framed folder checkboxes.
    let folder_sec = WidgetBox::new(BoxOrientation::Vertical, 9);
    folder_sec.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    folder_sec.pack_start(section_heading("Folder selection").into_owned_widget(), false, true, 0).unwrap();

    let select_all = CheckButton::new("Select all");
    select_all.set_inconsistent(true).unwrap();
    if let Ok(ctx) = select_all.widget().get_style_context() {
        let _ = ctx.add_class("master-check");
    }
    select_all.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
    folder_sec.pack_start(OwnedWidget::new(select_all.clone()), false, false, 0).unwrap();

    let files_frame = Frame::new(None).unwrap();
    files_frame.set_relief(FrameRelief::Outline).unwrap();
    files_frame.set_padding(if narrow { 14 } else { 17 }, if narrow { 7 } else { 10 }).unwrap();
    files_frame.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    files_frame.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    let files_grid = Grid::new();
    files_grid.set_column_homogeneous(true);
    files_grid.set_column_spacing(10);
    files_grid.set_row_spacing(if narrow { 2 } else { 6 });
    files_grid.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    files_grid.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    let f_docs = CheckButton::new("Documents");
    f_docs.set_icon(Some(ComboIcon::folder_gold()));
    f_docs.set_active(true).unwrap();

    let f_dl = CheckButton::new("Downloads");
    f_dl.set_icon(Some(ComboIcon::folder_mint()));

    let f_pics = CheckButton::new("Pictures");
    f_pics.set_icon(Some(ComboIcon::folder_lilac()));
    f_pics.set_active(true).unwrap();

    let folders = [f_docs, f_dl, f_pics];
    for (idx, cb) in folders.iter().enumerate() {
        cb.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
        let (c, r) = if narrow { (0, idx as i32) } else { (idx as i32, 0) };
        files_grid.attach_object(OwnedWidget::new(cb.clone()), GridAttachment::new(c, r, 1, 1).unwrap()).unwrap();
    }
    files_frame.set_content(Some(OwnedWidget::new(files_grid))).unwrap();
    folder_sec.pack_start(OwnedWidget::new(files_frame), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(folder_sec), false, true, 0).unwrap();

    // Wire tri-state Select all <-> folder children without recursive feedback.
    let syncing = std::rc::Rc::new(std::cell::Cell::new(false));
    let sync_master = {
        let master = select_all.clone();
        let children = folders.clone();
        let syncing = syncing.clone();
        std::rc::Rc::new(move || {
            if syncing.get() {
                return;
            }
            syncing.set(true);
            let n = children.iter().filter(|c| c.is_active()).count();
            match n {
                0 => {
                    let _ = master.set_inconsistent(false);
                    let _ = master.set_active(false);
                }
                k if k == children.len() => {
                    let _ = master.set_inconsistent(false);
                    let _ = master.set_active(true);
                }
                _ => {
                    let _ = master.set_active(false);
                    let _ = master.set_inconsistent(true);
                }
            }
            syncing.set(false);
        })
    };
    for child in &folders {
        let cb = sync_master.clone();
        let _ = child.connect_toggled(move |_| cb());
    }
    {
        let children = folders.clone();
        let syncing = syncing.clone();
        let _ = select_all.connect_toggled(move |change| {
            if syncing.get() {
                return;
            }
            syncing.set(true);
            let target = change.current;
            for c in &children {
                let _ = c.set_active(target);
            }
            syncing.set(false);
        });
    }

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let style_engine = attach_gallery_theme(&win, theme);
    CheckButtonsGallery {
        window: win,
        select_all,
        folders,
        style_engine,
    }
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let capture_dir = args
        .windows(2)
        .find(|w| w[0] == "--capture-dir")
        .map(|w| PathBuf::from(&w[1]));
    let dir = capture_dir.unwrap_or_else(|| PathBuf::from("target/classic_widgets_gallery"));
    std::fs::create_dir_all(&dir).expect("create output directory");

    set_theme(Theme::light());
    let scale_200 = ScaleFactor::new(2, 1).unwrap();
    let wide = build_classic_gallery(Theme::light(), false);
    let s1 = wide.window.render_offscreen_surface(680, 620, scale_200).expect("render default");
    save_png(&dir, "hextk_classic_widgets_200", &s1);

    wide.style_group.set_selected(1).unwrap();
    wide.position_group.set_selected(1).unwrap();
    wide.standard_combo.set_active(Some(1)).unwrap();
    wide.icon_combo.set_active(Some(2)).unwrap();
    wide.editable_combo.set_active(Some(3)).unwrap();
    wide.editable_combo.open_popup().unwrap();
    let s2 = wide.window.render_offscreen_surface(680, 620, scale_200).expect("render popup");
    save_png(&dir, "hextk_classic_widgets_popup_200", &s2);

    let narrow = build_classic_gallery(Theme::light(), true);
    let s3 = narrow.window.render_offscreen_surface(320, 820, scale_200).expect("render narrow");
    save_png(&dir, "hextk_classic_widgets_narrow_200", &s3);

    set_theme(Theme::dark());
    let dark = build_classic_gallery(Theme::dark(), false);
    let s4 = dark.window.render_offscreen_surface(680, 620, scale_200).expect("render dark");
    save_png(&dir, "hextk_classic_widgets_dark_200", &s4);

    set_theme(Theme::light());
    let checks = build_check_buttons_gallery(Theme::light(), false);
    let sc1 = checks.window.render_offscreen_surface(640, 390, scale_200).expect("render check buttons");
    save_png(&dir, "hextk_check_buttons_200", &sc1);

    let checks_narrow = build_check_buttons_gallery(Theme::light(), true);
    let sc2 = checks_narrow.window.render_offscreen_surface(320, 640, scale_200).expect("render check buttons narrow");
    save_png(&dir, "hextk_check_buttons_narrow_200", &sc2);
}
