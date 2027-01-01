//! Module: hex_toolkit.tests.classic_widgets
//! Purpose: Comprehensive acceptance verification and native multi-scale visual captures for
//! HexTk Classic Base Frame, Radio Button, Radio Box, and Combo Box widgets.
//! Created: 2026-12-26
//! Architecture: Exercises every ACCEPTANCE.md requirement across CPU and GPU backends,
//! Classic Light/Dark/Ocaso themes, EffectSettings toggles, MotionSettings, and pixel assertions.

#![deny(unsafe_code)]

use hex_toolkit::accessibility::{AccessibleRelationType, AccessibleRole};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::{CHECK_ROW_MIN_HEIGHT_PX, CHECK_TOUCH_TARGET_PX, CheckButton};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::combo_box::{
    COMBO_FIELD_MIN_HEIGHT_PX, COMBO_POPUP_MAX_HEIGHT_PX, COMBO_TOUCH_TARGET_PX, ComboBoxStyle,
    ComboBoxText, ComboIcon, ComboPopupDirection, compute_combo_popup_placement,
};
use hex_toolkit::css::CssProvider;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::frame::{Frame, FrameRelief, FrameStyle};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::gpu::GpuDrawList;
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::keysym::{keyval_from_name, unicode_to_keyval};
use hex_toolkit::label_decoration::{LabelAlignment, LabelDecoration, LabelRuleStyle, SectionHeading};
use hex_toolkit::motion::{MotionSettings, set_motion_settings};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::radio_box::RadioBox;
use hex_toolkit::radio_button::{RADIO_ROW_MIN_HEIGHT_PX, RADIO_TOUCH_TARGET_PX, RadioButton, RadioStyle};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::{STYLE_PROVIDER_PRIORITY_APPLICATION, StyleEnvironment};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::theme::{AccentColor, StyleEngine, Theme, ThemeColor, ThemeVariant, set_theme};
use hex_toolkit::widget::{Label, WidgetDrawContext};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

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

struct GalleryFixture {
    window: Window,
    sample_frames: [Frame; 4],
    style_group: RadioBox,
    position_group: RadioBox,
    standard_combo: ComboBoxText,
    editable_combo: ComboBoxText,
    icon_combo: ComboBoxText,
    disabled_combo: ComboBoxText,
    _engine: StyleEngine,
}

fn reset_globals() {
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
    set_motion_settings(MotionSettings::full());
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

fn attach_theme(win: &Window, theme: Theme) -> StyleEngine {
    let is_dark = theme.variant == ThemeVariant::Dark;
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _theme_binding = engine.bind_screen(&env, &screen);
    let app = CssProvider::new();
    app.load_from_data(
        if is_dark { GALLERY_DARK_CSS } else { GALLERY_CSS },
        STYLE_PROVIDER_PRIORITY_APPLICATION,
    )
    .expect("gallery css");
    let _app_binding = env.add_css_provider_for_screen(&screen, &app, STYLE_PROVIDER_PRIORITY_APPLICATION);
    bind_subtree(&OwnedWidget::new(win.clone()), &screen, &env);
    engine
}

fn new_decorated_window(title: &str) -> Window {
    let win = Window::new();
    win.set_title(Some(title)).unwrap();
    let bar = win.install_base_header_bar(Some(title), true).unwrap();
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
    .unwrap();
    win
}

fn allocate_window(win: &Window, width: u32, height: u32) {
    win.set_default_size(width as i32, height as i32);
    win.widget().show_all().unwrap();
    win.widget()
        .size_allocate(GdkRectangle { x: 0, y: 0, width: width as i32, height: height as i32 })
        .unwrap();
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

fn combo_cell(title: &str, combo: &ComboBoxText, dim: bool) -> WidgetBox {
    let cell = WidgetBox::new(BoxOrientation::Vertical, 6);
    cell.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    cell.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    let lbl = Label::new(title);
    lbl.set_xalign(0.0);
    if let Ok(ctx) = lbl.widget().get_style_context() {
        let _ = ctx.add_class("combo-field-label");
        if dim {
            let _ = ctx.add_class("dim");
        }
    }
    cell.pack_start(OwnedWidget::new(lbl), false, true, 0).unwrap();
    combo.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    combo.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    cell.pack_start(OwnedWidget::new(combo.clone()), false, true, 0).unwrap();
    cell
}

fn build_gallery(theme: Theme, narrow: bool) -> GalleryFixture {
    let win = new_decorated_window("HexTk Classic");
    let root = WidgetBox::new(BoxOrientation::Vertical, if narrow { 18 } else { 20 });
    let pad_h = if narrow { 15 } else { 28 };
    root.widget().set_margin_start(pad_h);
    root.widget().set_margin_end(pad_h);
    root.widget().set_margin_top(if narrow { 16 } else { 20 });
    root.widget().set_margin_bottom(if narrow { 20 } else { 24 });
    root.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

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

    let mut samples = Vec::with_capacity(4);
    for (idx, (name, relief)) in [
        ("Outline", FrameRelief::Outline),
        ("Raised", FrameRelief::Raised),
        ("Sunken", FrameRelief::Sunken),
        ("Etched", FrameRelief::Etched),
    ]
    .into_iter()
    .enumerate()
    {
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
        let (c, r) = if narrow { ((idx % 2) as i32, (idx / 2) as i32) } else { (idx as i32, 0) };
        frames_grid.attach_object(OwnedWidget::new(frame.clone()), GridAttachment::new(c, r, 1, 1).unwrap()).unwrap();
        samples.push(frame);
    }
    let sample_frames: [Frame; 4] = samples.try_into().ok().unwrap();
    frames_sec.pack_start(OwnedWidget::new(frames_grid), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(frames_sec), false, true, 0).unwrap();

    let radio_sec = WidgetBox::new(BoxOrientation::Vertical, 12);
    radio_sec.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    radio_sec.pack_start(section_heading("Radio boxes").into_owned_widget(), false, true, 0).unwrap();

    let style_group = RadioBox::new(Some("Frame style")).unwrap();
    for item in ["Outline", "Raised", "Sunken", "Etched"] {
        style_group.add(item).unwrap();
    }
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

    let sg_r = style_group.clone();
    let pg_r = position_group.clone();
    style_group.connect_changed(move |sel| {
        let relief = match sel {
            Some(0) => FrameRelief::Outline,
            Some(1) => FrameRelief::Raised,
            Some(2) => FrameRelief::Sunken,
            Some(3) => FrameRelief::Etched,
            _ => FrameRelief::Outline,
        };
        let _ = sg_r.set_relief(relief);
        let _ = pg_r.set_relief(relief);
    });

    let sg_p = style_group.clone();
    let pg_p = position_group.clone();
    position_group.connect_changed(move |sel| {
        let align = match sel {
            Some(0) => LabelAlignment::Start,
            Some(1) => LabelAlignment::Center,
            Some(2) => LabelAlignment::End,
            _ => LabelAlignment::Start,
        };
        sg_p.set_caption_alignment(align);
        pg_p.set_caption_alignment(align);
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

    for (idx, cell) in [
        combo_cell("Standard", &standard_combo, false),
        combo_cell("Editable", &editable_combo, false),
        combo_cell("With icon", &icon_combo, false),
        combo_cell("Disabled", &disabled_combo, true),
    ]
    .into_iter()
    .enumerate()
    {
        let (c, r) = if narrow { (0, idx as i32) } else { ((idx % 2) as i32, (idx / 2) as i32) };
        combo_grid.attach_object(OwnedWidget::new(cell), GridAttachment::new(c, r, 1, 1).unwrap()).unwrap();
    }
    combo_sec.pack_start(OwnedWidget::new(combo_grid), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(combo_sec), false, true, 0).unwrap();

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let engine = attach_theme(&win, theme);
    GalleryFixture {
        window: win,
        sample_frames,
        style_group,
        position_group,
        standard_combo,
        editable_combo,
        icon_combo,
        disabled_combo,
        _engine: engine,
    }
}

fn save_capture_if_requested(name: &str, surface: &CpuSurface) {
    let Ok(dir) = std::env::var("HEXTK_CAPTURE_CLASSIC_WIDGETS_DIR") else {
        return;
    };
    let path = PathBuf::from(dir).join(format!("{name}.png"));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(&path, png.bytes()).expect("write png");
}

fn crop_surface_zoom(src: &CpuSurface, x0: u32, y0: u32, w: u32, h: u32, zoom: u32) -> CpuSurface {
    let dims = PixelDimensions::new((w * zoom).max(1), (h * zoom).max(1)).unwrap();
    let mut out = CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap();
    for dy in 0..h {
        for dx in 0..w {
            let px = src.pixel(x0 + dx, y0 + dy).unwrap_or(RgbaPixel::TRANSPARENT);
            for zy in 0..zoom {
                for zx in 0..zoom {
                    let _ = out.set_pixel(dx * zoom + zx, dy * zoom + zy, px);
                }
            }
        }
    }
    out
}

fn max_channel_diff(a: RgbaPixel, b: RgbaPixel) -> u8 {
    a.red
        .abs_diff(b.red)
        .max(a.green.abs_diff(b.green))
        .max(a.blue.abs_diff(b.blue))
        .max(a.alpha.abs_diff(b.alpha))
}

// ============================================================================
// 1. Native gallery interactions (ACCEPTANCE.md: Native gallery)
// ============================================================================

#[test]
fn gallery_interactions_frames_radios_and_combos() {
    reset_globals();
    let g = build_gallery(Theme::light(), false);
    allocate_window(&g.window, 680, 620);

    // All four fixed sample reliefs present.
    assert_eq!(g.sample_frames[0].relief(), FrameRelief::Outline);
    assert_eq!(g.sample_frames[1].relief(), FrameRelief::Raised);
    assert_eq!(g.sample_frames[2].relief(), FrameRelief::Sunken);
    assert_eq!(g.sample_frames[3].relief(), FrameRelief::Etched);

    // Frame style changes both radio containers without changing fixed samples.
    for (idx, expected) in [
        (1, FrameRelief::Raised),
        (2, FrameRelief::Sunken),
        (3, FrameRelief::Etched),
        (0, FrameRelief::Outline),
    ] {
        g.style_group.set_selected(idx).unwrap();
        assert_eq!(g.style_group.relief(), expected);
        assert_eq!(g.position_group.relief(), expected);
        assert_eq!(g.sample_frames[0].relief(), FrameRelief::Outline);
        assert_eq!(g.sample_frames[1].relief(), FrameRelief::Raised);
        assert_eq!(g.sample_frames[2].relief(), FrameRelief::Sunken);
        assert_eq!(g.sample_frames[3].relief(), FrameRelief::Etched);
    }

    // Caption position moves both legends; Automatic stays disabled.
    g.position_group.set_selected(1).unwrap();
    assert_eq!(g.style_group.caption_alignment(), LabelAlignment::Center);
    assert_eq!(g.position_group.caption_alignment(), LabelAlignment::Center);
    g.position_group.set_selected(2).unwrap();
    assert_eq!(g.style_group.caption_alignment(), LabelAlignment::End);
    assert_eq!(g.position_group.caption_alignment(), LabelAlignment::End);
    g.position_group.set_selected(3).unwrap();
    assert_eq!(g.position_group.selected(), Some(2), "disabled Automatic must stay unselected");
    assert!(!g.position_group.option(3).unwrap().widget().is_sensitive());

    // Standard selects all 4 options.
    for (idx, label) in [(0, "Name"), (1, "Date modified"), (2, "Type"), (3, "Size")] {
        g.standard_combo.set_active(Some(idx)).unwrap();
        assert_eq!(g.standard_combo.text(), label);
    }

    // Editable accepts presets and custom values like 112%.
    for zoom in ["75%", "100%", "125%", "150%", "200%", "112%"] {
        g.editable_combo.set_text(zoom).unwrap();
        assert_eq!(g.editable_combo.text(), zoom);
    }

    // With icon updates both icon and text together.
    let expected_icons = [
        (0, "Documents", ComboIcon::folder_gold()),
        (1, "Desktop", ComboIcon::folder_azure()),
        (2, "Downloads", ComboIcon::folder_mint()),
        (3, "Pictures", ComboIcon::folder_lilac()),
    ];
    for (idx, label, icon) in expected_icons {
        g.icon_combo.set_active(Some(idx)).unwrap();
        assert_eq!(g.icon_combo.text(), label);
        assert_eq!(g.icon_combo.combo_box().row_icon(idx), Some(icon));
    }

    // Disabled shows Automatic and ignores pointer and keyboard activation.
    assert_eq!(g.disabled_combo.text(), "Automatic");
    assert!(!g.disabled_combo.widget().is_sensitive());
    let d_alloc = g.disabled_combo.widget().allocation();
    assert!(!g.disabled_combo.click_field_at(d_alloc.x + 10, d_alloc.y + 10).unwrap());
    assert!(!g.disabled_combo.is_popup_open());
    assert!(!g.disabled_combo.handle_key_press(keyval_from_name("Down"), 0).unwrap());

    // Borderless FrameRelief::None verified separately with explicit padding preserved.
    let win_none = new_decorated_window("Borderless");
    let borderless = Frame::new(None).unwrap();
    borderless.set_relief(FrameRelief::None).unwrap();
    borderless.set_padding(22, 14).unwrap();
    let inner = Label::new("Borderless content");
    borderless.set_content(Some(OwnedWidget::new(inner.clone()))).unwrap();
    win_none.set_child(Some(&OwnedWidget::new(borderless.clone()))).unwrap();
    let _eng = attach_theme(&win_none, Theme::light());
    allocate_window(&win_none, 300, 140);
    let f_alloc = borderless.widget().allocation();
    let c_alloc = inner.widget().allocation();
    assert!(c_alloc.x >= f_alloc.x + 22, "borderless frame must honor horizontal padding");
    assert!(c_alloc.y >= f_alloc.y + 14, "borderless frame must honor vertical padding");
}

// ============================================================================
// 2. Frame visual quality: caption gap clarity, notch-free corners & edge cases
// ============================================================================

#[test]
fn frame_caption_gap_clarity_continuous_corners_and_edge_cases() {
    reset_globals();
    let scale = ScaleFactor::new(2, 1).unwrap();

    // Baseline pure silver window (no children) for strict pixel-by-pixel caption gap verification.
    let baseline_win = new_decorated_window("Silver");
    let _base_eng = attach_theme(&baseline_win, Theme::light());
    let base_surf = baseline_win.render_offscreen_surface(360, 220, scale).unwrap();

    // Explicit pixel assertion 1: ZERO lines/highlights/shadows crossing the caption gap for ALL reliefs!
    for relief in [
        FrameRelief::Outline,
        FrameRelief::Raised,
        FrameRelief::Sunken,
        FrameRelief::Etched,
    ] {
        for align in [LabelAlignment::Start, LabelAlignment::Center, LabelAlignment::End] {
            let win = new_decorated_window("Silver");
            let frame = Frame::new(Some("Frame style")).unwrap();
            frame.set_relief(relief).unwrap();
            frame.set_caption_alignment(align);
            frame.widget().set_margin_start(24);
            frame.widget().set_margin_end(24);
            frame.widget().set_margin_top(24);
            frame.widget().set_margin_bottom(24);
            let child = Label::new("Interior");
            frame.set_content(Some(OwnedWidget::new(child))).unwrap();
            win.set_child(Some(&OwnedWidget::new(frame.clone()))).unwrap();
            let _eng = attach_theme(&win, Theme::light());

            let surf = win.render_offscreen_surface(360, 220, scale).unwrap();
            let snap = frame.snapshot();
            let alloc = snap.allocation.expect("frame allocated");
            let label_rect = alloc.label.expect("caption allocated");
            let (gap_l, gap_r) = frame.caption_gap().expect("caption gap");
            assert!(
                (f64::from(label_rect.x) - gap_l) >= 6.0 && (gap_r - f64::from(label_rect.x + label_rect.width)) >= 6.0,
                "expected ~8 px symmetric clearance around caption for {relief:?}/{align:?}"
            );

            // Inspect the open 8 px clearance strips immediately left and right of the shaped text
            // across the top border + bevel band (y = border_top - 1 .. border_top + 3).
            let top_y = alloc.border_box.y;
            let left_clear_x = ((gap_l + 2.0).round() as i32)..(label_rect.x - 1);
            let right_clear_x = (label_rect.x + label_rect.width + 2)..((gap_r - 2.0).round() as i32);
            for lx in left_clear_x.chain(right_clear_x) {
                for ly in (top_y - 1)..=(top_y + 2) {
                    let px = (lx * 2) as u32;
                    let py = (ly * 2) as u32;
                    let got = surf.pixel(px, py).unwrap();
                    let expected = base_surf.pixel(px, py).unwrap();
                    let diff = max_channel_diff(got, expected);
                    assert!(
                        diff <= 3,
                        "caption gap contaminated for {relief:?} ({align:?}) at logical ({lx},{ly}): got {got:?}, silver {expected:?} (diff {diff})"
                    );
                }
            }
        }
    }

    // Explicit pixel assertion 2: Continuous, notch-free bottom-left and top-right rounded corners
    // on Etched, Raised, and Sunken frames at 200% scale.
    for relief in [FrameRelief::Etched, FrameRelief::Raised, FrameRelief::Sunken] {
        let win = new_decorated_window("Corners");
        let frame = Frame::new(None).unwrap();
        frame.set_relief(relief).unwrap();
        frame.set_corner_radius(Some(8.0)).unwrap();
        frame.widget().set_margin_start(30);
        frame.widget().set_margin_end(30);
        frame.widget().set_margin_top(26);
        frame.widget().set_margin_bottom(26);
        win.set_child(Some(&OwnedWidget::new(frame.clone()))).unwrap();
        let _eng = attach_theme(&win, Theme::light());
        let surf = win.render_offscreen_surface(360, 220, scale).unwrap();
        let bb = frame.snapshot().allocation.unwrap().border_box;

        // Sample along the rounded corner arcs (r = 8) on all four corners.
        // Etched offsets its +1 highlight stroke inside bb, so its groove sits 1 px inset on right/bottom.
        let r = 8.0_f64;
        let rb_inset = if relief == FrameRelief::Etched { 1.0 } else { 0.0 };
        let tl_cx = f64::from(bb.x) + r;
        let tl_cy = f64::from(bb.y) + r;
        let tr_cx = f64::from(bb.x + bb.width) - rb_inset - r;
        let tr_cy = f64::from(bb.y) + r;
        let br_cx = f64::from(bb.x + bb.width) - rb_inset - r;
        let br_cy = f64::from(bb.y + bb.height) - rb_inset - r;
        let bl_cx = f64::from(bb.x) + r;
        let bl_cy = f64::from(bb.y + bb.height) - rb_inset - r;

        for (corner_name, cx, cy, start_deg, end_deg) in [
            ("top-left", tl_cx, tl_cy, 195.0_f64, 255.0_f64),
            ("top-right", tr_cx, tr_cy, -75.0_f64, -15.0_f64),
            ("bottom-right", br_cx, br_cy, 15.0_f64, 75.0_f64),
            ("bottom-left", bl_cx, bl_cy, 105.0_f64, 165.0_f64),
        ] {
            for deg in (start_deg as i32..=end_deg as i32).step_by(10) {
                let rad = f64::from(deg).to_radians();
                // Check within radial band around the corner arc for continuous stroke contrast.
                let mut found_stroke = false;
                for dr in [-1.5_f64, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5] {
                    let sx = ((cx + (r + dr) * rad.cos()) * 2.0).round() as u32;
                    let sy = ((cy + (r + dr) * rad.sin()) * 2.0).round() as u32;
                    let got = surf.pixel(sx, sy).unwrap();
                    let bg = base_surf.pixel(sx, sy).unwrap();
                    if max_channel_diff(got, bg) >= 10 {
                        found_stroke = true;
                        break;
                    }
                }
                assert!(
                    found_stroke,
                    "corner notch/break detected on {relief:?} {corner_name} arc at {deg} deg"
                );
            }
        }
    }

    // Edge cases: no caption, square corners (0.0), nested frames, long translated caption, RTL.
    let edge_win = new_decorated_window("Edges");
    let outer = Frame::new(Some("Configuración avanzada de apariencia y bordes largos")).unwrap();
    outer.set_relief(FrameRelief::Etched).unwrap();
    outer.set_corner_radius(Some(0.0)).unwrap();
    assert_eq!(outer.resolved_corner_radius(), 0.0);

    let nested = Frame::new(None).unwrap();
    nested.set_relief(FrameRelief::Sunken).unwrap();
    nested.set_content(Some(OwnedWidget::new(Label::new("Nested child")))).unwrap();
    outer.set_content(Some(OwnedWidget::new(nested.clone()))).unwrap();
    outer.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    edge_win.set_child(Some(&OwnedWidget::new(outer.clone()))).unwrap();
    let _eng = attach_theme(&edge_win, Theme::light());
    let edge_surf = edge_win.render_offscreen_surface(420, 200, ScaleFactor::new(1, 1).unwrap()).unwrap();
    assert_eq!(edge_surf.dimensions().width(), 420);
    assert!(nested.snapshot().allocation.unwrap().label.is_none(), "no-caption frame has no caption row");
    assert!(outer.snapshot().allocation.unwrap().label.is_some());
}

// ============================================================================
// 3. Radio Button 8 states, animations, reduced motion & zero idle wakeups
// ============================================================================

#[test]
fn radio_button_eight_states_animations_reduced_motion_and_zero_idle_wakeups() {
    reset_globals();

    // Render all 8 visual states and verify distinct pixels.
    let render_state = |selected: bool, hovered: bool, pressed: bool, focused: bool, disabled: bool| -> Vec<RgbaPixel> {
        set_motion_settings(MotionSettings::reduced());
        let win = new_decorated_window("Radio states");
        let leader = RadioButton::new("Leader");
        let target = RadioButton::new_from("Option", &leader).unwrap();
        let vbox = WidgetBox::new(BoxOrientation::Vertical, 4);
        vbox.widget().set_margin_start(16);
        vbox.widget().set_margin_top(12);
        vbox.pack_start(OwnedWidget::new(leader.clone()), false, false, 0).unwrap();
        vbox.pack_start(OwnedWidget::new(target.clone()), false, false, 0).unwrap();
        win.set_child(Some(&OwnedWidget::new(vbox))).unwrap();
        let _eng = attach_theme(&win, Theme::light());
        if selected {
            target.set_active(true).unwrap();
        }
        if disabled {
            target.widget().set_sensitive(false).unwrap();
        }
        if hovered {
            target.set_hovered(true);
        }
        if pressed {
            target.set_pressed(true);
        }
        if focused {
            let _ = target.widget().grab_focus();
        }
        win.render_offscreen_surface(220, 140, ScaleFactor::new(1, 1).unwrap())
            .unwrap()
            .pixels()
            .to_vec()
    };

    let s_normal = render_state(false, false, false, false, false);
    let s_hover = render_state(false, true, false, false, false);
    let s_pressed = render_state(false, true, true, false, false);
    let s_selected = render_state(true, false, false, false, false);
    let s_sel_hover = render_state(true, true, false, false, false);
    let s_focused = render_state(false, false, false, true, false);
    let s_disabled = render_state(false, false, false, false, true);
    let s_dis_sel = render_state(true, false, false, false, true);

    assert_ne!(s_normal, s_hover, "hover state must be visually distinct");
    assert_ne!(s_hover, s_pressed, "pressed state must be visually distinct");
    assert_ne!(s_normal, s_selected, "selected state must be visually distinct");
    assert_ne!(s_selected, s_sel_hover, "selected+hovered state must be visually distinct");
    assert_ne!(s_normal, s_focused, "focused state must show distinct focus ring");
    assert_ne!(s_normal, s_disabled, "disabled state must be muted");
    assert_ne!(s_disabled, s_dis_sel, "disabled+selected must retain checked dot");
    assert_ne!(s_selected, s_dis_sel, "disabled+selected must be muted compared to enabled");

    // Interruptible selection (~130 ms) and hover (~140 ms) transitions + rapid reversals.
    set_motion_settings(MotionSettings::full());
    let r1 = RadioButton::new("A");
    let r2 = RadioButton::new_from("B", &r1).unwrap();
    assert!(!r2.is_animating(), "at rest after initial setup");
    assert_eq!(r2.selection_progress(), 0.0);

    r2.set_active(true).unwrap();
    assert!(r2.is_animating());
    assert!(r2.step_transitions(65.0), "still mid-transition at 65 ms");
    let mid = r2.selection_progress();
    assert!(mid > 0.1 && mid < 0.99, "expected mid selection progress, got {mid}");

    // Reverse selection mid-flight: must start from current value without jumping.
    r1.set_active(true).unwrap();
    assert!((r2.selection_progress() - mid).abs() < 0.05, "reversal must start from current value");
    assert!(!r2.step_transitions(200.0), "must finish and stop animating");
    assert!(!r2.is_animating(), "zero idle wakeups once settled");
    assert_eq!(r2.selection_progress(), 0.0);

    // Rapid hover enter/leave reversal.
    r2.set_hovered(true);
    assert!(r2.step_transitions(70.0));
    let hov_mid = r2.hover_progress();
    assert!(hov_mid > 0.1 && hov_mid < 0.99);
    r2.set_hovered(false);
    assert!((r2.hover_progress() - hov_mid).abs() < 0.05);
    assert!(!r2.step_transitions(200.0));
    assert!(!r2.is_animating());
    assert_eq!(r2.hover_progress(), 0.0);

    // Reduced motion and animations off snap immediately with zero idle timers.
    set_motion_settings(MotionSettings::reduced());
    r2.set_active(true).unwrap();
    assert!(!r2.is_animating());
    assert_eq!(r2.selection_progress(), 1.0);
    r2.set_hovered(true);
    assert!(!r2.is_animating());
    assert_eq!(r2.hover_progress(), 1.0);

    set_motion_settings(MotionSettings::off());
    r1.set_active(true).unwrap();
    assert!(!r2.is_animating());
    assert_eq!(r2.selection_progress(), 0.0);
    assert!(r2.widget().attached_frame_clock().is_none());

    // Standard >= 31 px row height and >= 44 px touch target height.
    let win_sz = new_decorated_window("Radio heights");
    let rb = RadioButton::new("Touch option");
    win_sz.set_child(Some(&OwnedWidget::new(rb.clone()))).unwrap();
    let _eng = attach_theme(&win_sz, Theme::light());
    win_sz.widget().show_all().unwrap();
    assert!(rb.widget().get_preferred_height().unwrap().minimum >= RADIO_ROW_MIN_HEIGHT_PX as i32);
    rb.set_touch_target(true);
    assert!(rb.widget().get_preferred_height().unwrap().minimum >= RADIO_TOUCH_TARGET_PX as i32);
    reset_globals();
}

// ============================================================================
// 4. Radio Box exclusivity, keyboard navigation, change counts & accessibility
// ============================================================================

#[test]
fn radio_box_exclusivity_keyboard_navigation_change_counts_and_accessibility() {
    reset_globals();
    let win = new_decorated_window("RadioBox");
    let group = RadioBox::new(Some("Caption position")).unwrap();
    group.add("Left").unwrap();
    group.add_disabled("Disabled mid").unwrap();
    group.add("Center").unwrap();
    group.add("Right").unwrap();
    group.add_disabled("Automatic").unwrap();
    win.set_child(Some(&OwnedWidget::new(group.clone()))).unwrap();
    let _eng = attach_theme(&win, Theme::light());
    allocate_window(&win, 360, 260);

    let changes = Rc::new(Cell::new(0usize));
    let changes_cb = changes.clone();
    group.connect_changed(move |_| changes_cb.set(changes_cb.get() + 1));

    // Initial selection is 0; repeating 0 emits zero notifications.
    assert_eq!(group.selected(), Some(0));
    group.set_selected(0).unwrap();
    assert_eq!(changes.get(), 0);

    // Selecting disabled option emits zero notifications and leaves selection unchanged.
    group.set_selected(1).unwrap();
    assert_eq!(group.selected(), Some(0));
    assert_eq!(changes.get(), 0);

    // Programmatic selection emits exactly 1 notification and preserves mutual exclusivity.
    group.set_selected(2).unwrap();
    assert_eq!(group.selected(), Some(2));
    assert_eq!(changes.get(), 1);
    assert_eq!(group.options().iter().filter(|r| r.is_active()).count(), 1);

    // Label/button activation uses identical selection logic and emits exactly 1 change.
    group.option(3).unwrap().activate().unwrap();
    assert_eq!(group.selected(), Some(3));
    assert_eq!(changes.get(), 2);

    // Keyboard navigation: Down wraps past disabled 4 -> 0; Up skips disabled 1; Home/End skip disabled!
    assert!(group.handle_key_press(keyval_from_name("Down"), 0).unwrap());
    assert_eq!(group.selected(), Some(0), "Down must skip disabled Automatic and wrap to 0");
    assert_eq!(changes.get(), 3);

    assert!(group.handle_key_press(keyval_from_name("Down"), 0).unwrap());
    assert_eq!(group.selected(), Some(2), "Down must skip disabled index 1");
    assert_eq!(changes.get(), 4);

    assert!(group.handle_key_press(keyval_from_name("End"), 0).unwrap());
    assert_eq!(group.selected(), Some(3), "End must select last enabled option");

    assert!(group.handle_key_press(keyval_from_name("Home"), 0).unwrap());
    assert_eq!(group.selected(), Some(0), "Home must select first enabled option");

    assert!(group.handle_key_press(keyval_from_name("space"), 0).unwrap());
    assert_eq!(group.selected(), Some(0));

    // Tab / Shift+Tab are passed through to container focus traversal (not swallowed).
    assert!(!group.handle_key_press(keyval_from_name("Tab"), 0).unwrap());
    assert!(!group.handle_key_press(keyval_from_name("ISO_Left_Tab"), 0).unwrap());

    // Multi-column & horizontal orientation layouts render cleanly.
    group.set_orientation(BoxOrientation::Horizontal).unwrap();
    group.set_columns(2).unwrap();
    group.set_spacing(8);
    let surf = win.render_offscreen_surface(360, 220, ScaleFactor::new(1, 1).unwrap()).unwrap();
    assert_eq!(surf.dimensions().width(), 360);

    // Accessibility verification: group name, option roles, labels, selection, disabled & MemberOf relation.
    let group_acc = group.widget().get_accessible().unwrap();
    assert_eq!(group_acc.get_name().as_deref(), Some("Caption position"));
    let opt0_acc = group.option(0).unwrap().widget().get_accessible().unwrap();
    assert_eq!(opt0_acc.get_role(), AccessibleRole::RADIO_BUTTON);
    assert_eq!(opt0_acc.get_name().as_deref(), Some("Left"));
    assert!(
        opt0_acc
            .relation_targets(AccessibleRelationType::MemberOf)
            .iter()
            .any(|t| t.same_object(&group_acc))
    );
    assert!(!group.option(4).unwrap().widget().is_sensitive());
}

// ============================================================================
// 5. Combo Box all 4 modes, popup interactions, placement, entry & a11y
// ============================================================================

#[test]
fn combo_box_modes_popup_interactions_placement_scrolling_entry_and_accessibility() {
    reset_globals();
    let win = new_decorated_window("Combo tests");
    let root = WidgetBox::new(BoxOrientation::Vertical, 12);
    root.widget().set_margin_start(20);
    root.widget().set_margin_end(20);
    root.widget().set_margin_top(20);

    let std_combo = ComboBoxText::new().unwrap();
    std_combo.append_text("Alpha").unwrap();
    std_combo.append_disabled("Beta (disabled)").unwrap();
    std_combo.append_separator().unwrap();
    std_combo.append_text("Gamma").unwrap();
    std_combo.append_text("Delta").unwrap();
    std_combo.set_active(Some(0)).unwrap();

    let edit_combo = ComboBoxText::new_with_entry().unwrap();
    for item in ["75%", "100%", "125%", "150%", "200%"] {
        edit_combo.append_text(item).unwrap();
    }
    edit_combo.set_active(Some(1)).unwrap();

    root.pack_start(OwnedWidget::new(std_combo.clone()), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(edit_combo.clone()), false, true, 0).unwrap();
    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let _eng = attach_theme(&win, Theme::light());
    allocate_window(&win, 400, 320);

    // Minimum heights (36 px standard, >= 44 px touch target).
    assert!(std_combo.widget().get_preferred_height().unwrap().minimum >= COMBO_FIELD_MIN_HEIGHT_PX as i32);
    std_combo.set_touch_target(true);
    assert!(std_combo.widget().get_preferred_height().unwrap().minimum >= COMBO_TOUCH_TARGET_PX as i32);
    std_combo.set_touch_target(false);

    // Toggle popup via field click & verify accessibility expanded state.
    let alloc = std_combo.widget().allocation();
    assert!(std_combo.click_field_at(alloc.x + 12, alloc.y + 12).unwrap());
    assert!(std_combo.is_popup_open());
    let acc = std_combo.widget().get_accessible().unwrap();
    assert_eq!(acc.get_role(), AccessibleRole::COMBO_BOX);
    assert!(acc.is_expanded());
    assert_eq!(acc.get_value().as_deref(), Some("Alpha"));

    // Navigation skips disabled row 1 and separator row 2 -> highlights row 3 (Gamma),
    // while committed selection remains 0 (Alpha)!
    assert!(std_combo.handle_key_press(keyval_from_name("Down"), 0).unwrap());
    assert_eq!(std_combo.highlighted_index(), Some(3));
    assert_eq!(std_combo.active(), Some(0), "highlight must remain independent from committed selection");

    // Escape dismisses WITHOUT committing highlighted row 3.
    assert!(std_combo.handle_key_press(keyval_from_name("Escape"), 0).unwrap());
    assert!(!std_combo.is_popup_open());
    assert_eq!(std_combo.active(), Some(0));
    assert!(!acc.is_expanded());

    // Open again, navigate to End (Delta = 4), commit with Enter -> emits change once and closes.
    let change_count = Rc::new(Cell::new(0usize));
    let cc = change_count.clone();
    std_combo.connect_changed(move |_| cc.set(cc.get() + 1));
    std_combo.open_popup().unwrap();
    assert!(std_combo.handle_key_press(keyval_from_name("End"), 0).unwrap());
    assert_eq!(std_combo.highlighted_index(), Some(4));
    assert!(std_combo.handle_key_press(keyval_from_name("Return"), 0).unwrap());
    assert!(!std_combo.is_popup_open());
    assert_eq!(std_combo.active(), Some(4));
    assert_eq!(std_combo.text(), "Delta");
    assert_eq!(change_count.get(), 1);

    // Home/PageUp/PageDown & outside click dismissal without commit.
    std_combo.open_popup().unwrap();
    assert!(std_combo.handle_key_press(keyval_from_name("Home"), 0).unwrap());
    assert_eq!(std_combo.highlighted_index(), Some(0));
    assert!(std_combo.handle_key_press(keyval_from_name("Page_Down"), 0).unwrap());
    assert_eq!(std_combo.highlighted_index(), Some(4));
    assert!(std_combo.handle_key_press(keyval_from_name("Page_Up"), 0).unwrap());
    assert_eq!(std_combo.highlighted_index(), Some(0));
    assert!(std_combo.combo_box().click_outside_popup().unwrap());
    assert!(!std_combo.is_popup_open());
    assert_eq!(std_combo.active(), Some(4), "outside click must not commit highlight");

    // Case-insensitive prefix type-ahead search in non-editable mode.
    assert!(std_combo.handle_key_press(unicode_to_keyval('g'), 0).unwrap());
    assert_eq!(std_combo.text(), "Gamma");
    assert!(std_combo.handle_key_press(unicode_to_keyval('a'), 0).unwrap());
    assert_eq!(std_combo.text(), "Gamma");

    // Removing the active row leaves predictable empty selection (None).
    std_combo.remove(3).unwrap();
    assert_eq!(std_combo.active(), None);
    assert_eq!(std_combo.text(), "");

    // Empty list popup open stays cleanly closed without panic.
    let empty_combo = ComboBoxText::new().unwrap();
    empty_combo.open_popup().unwrap();
    assert!(!empty_combo.is_popup_open());

    // Editable Entry caret, selection, accented text, IM composition, custom values & validator.
    let entry = edit_combo.entry().expect("editable combo embeds native Entry");
    edit_combo.set_text("112%").unwrap();
    assert_eq!(entry.get_text().unwrap(), "112%");
    entry.editable().select_region(0, Some(3));
    let sel = entry.editable().get_selection_bounds();
    assert!(sel.selected && sel.bounds.start == 0 && sel.bounds.end == 3);
    entry.set_text("112% café naïve").unwrap();
    assert_eq!(edit_combo.text(), "112% café naïve");
    entry.editable().set_position(None);
    entry.commit_text(" é").unwrap();
    assert!(entry.get_text().unwrap().ends_with("é"));
    assert!(entry.preedit().text.is_empty());
    edit_combo.set_validator(Some(Rc::new(|s| s.ends_with('%'))));
    assert!(edit_combo.validate_text("135%"));
    assert!(!edit_combo.validate_text("invalid"));
    assert!(edit_combo.set_text("invalid").is_err());
    assert!(edit_combo.set_text("135%").is_ok());

    // Dynamic monitor work-area placement near every edge + long list scrolling.
    let work = GdkRectangle { x: 0, y: 0, width: 800, height: 600 };
    // Near top -> prefers Below.
    let top_place = compute_combo_popup_placement(
        GdkRectangle { x: 100, y: 40, width: 220, height: 36 },
        work,
        220,
        160,
        COMBO_POPUP_MAX_HEIGHT_PX,
    );
    assert_eq!(top_place.direction, ComboPopupDirection::Below);
    assert!(!top_place.scrollable);

    // Near bottom -> flips Above.
    let bot_place = compute_combo_popup_placement(
        GdkRectangle { x: 100, y: 540, width: 220, height: 36 },
        work,
        220,
        160,
        COMBO_POPUP_MAX_HEIGHT_PX,
    );
    assert_eq!(bot_place.direction, ComboPopupDirection::Above);
    assert!(bot_place.rect.y + bot_place.rect.height <= 540);

    // Near right edge -> clamps inside work area horizontally.
    let right_place = compute_combo_popup_placement(
        GdkRectangle { x: 700, y: 100, width: 200, height: 36 },
        work,
        200,
        120,
        COMBO_POPUP_MAX_HEIGHT_PX,
    );
    assert!(right_place.rect.x + right_place.rect.width <= work.x + work.width);

    // Near left edge -> clamps inside work area horizontally.
    let left_place = compute_combo_popup_placement(
        GdkRectangle { x: -40, y: 100, width: 200, height: 36 },
        work,
        200,
        120,
        COMBO_POPUP_MAX_HEIGHT_PX,
    );
    assert!(left_place.rect.x >= work.x);

    // Long list scrolling without silently committing a different selection.
    let long_combo = ComboBoxText::new().unwrap();
    for i in 0..25 {
        long_combo.append_text(&format!("Item {i:02}")).unwrap();
    }
    long_combo.set_active(Some(0)).unwrap();
    let long_win = new_decorated_window("Long list");
    let clip_frame = Frame::new(Some("Clipped parent")).unwrap();
    clip_frame.set_content(Some(OwnedWidget::new(long_combo.clone()))).unwrap();
    long_win.set_child(Some(&OwnedWidget::new(clip_frame))).unwrap();
    let _eng2 = attach_theme(&long_win, Theme::light());
    allocate_window(&long_win, 340, 300);
    long_combo.open_popup().unwrap();
    let lp = long_combo.popup_placement().expect("popup placement");
    assert!(lp.scrollable && lp.max_scroll > 0);
    let scrolled = long_combo.combo_box().scroll_popup_wheel(2);
    assert!(scrolled > 0);
    assert_eq!(long_combo.active(), Some(0), "wheel scroll must not silently commit");
    let surf = long_win.render_offscreen_surface(340, 300, ScaleFactor::new(1, 1).unwrap()).unwrap();
    assert_eq!(surf.dimensions().width(), 340);
}

// ============================================================================
// 6. Themes (Light/Dark/Ocaso), Effects Off, GPU DrawList & Partial Repaint
// ============================================================================

#[test]
fn themes_effects_off_cpu_gpu_parity_and_partial_repaint() {
    reset_globals();
    let g_light = build_gallery(Theme::light(), false);
    g_light.style_group.set_selected(1).unwrap();
    g_light.editable_combo.open_popup().unwrap();
    let light_surf = g_light.window.render_offscreen_surface(680, 620, ScaleFactor::new(1, 1).unwrap()).unwrap();

    // Effects independently disabled: gradients off, shadows off, highlights off.
    set_effect_settings(EffectSettings::off());
    let f_off = FrameStyle::current();
    let r_off = RadioStyle::current();
    let c_off = ComboBoxStyle::current();
    assert!(!f_off.gradients_enabled && !f_off.shadows_enabled && !f_off.highlights_enabled);
    assert!(!r_off.gradients_enabled && !r_off.shadows_enabled && !r_off.highlights_enabled);
    assert!(!c_off.gradients_enabled && !c_off.shadows_enabled && !c_off.highlights_enabled);
    let off_surf = g_light.window.render_offscreen_surface(680, 620, ScaleFactor::new(1, 1).unwrap()).unwrap();
    assert_ne!(light_surf.pixels(), off_surf.pixels(), "effects off must change rendered output");
    set_effect_settings(EffectSettings::full());

    // Classic Dark theme isolation.
    set_theme(Theme::dark());
    let g_dark = build_gallery(Theme::dark(), false);
    let dark_surf = g_dark.window.render_offscreen_surface(680, 620, ScaleFactor::new(1, 1).unwrap()).unwrap();
    assert_ne!(light_surf.pixels(), dark_surf.pixels());

    // Hexface Ocaso custom theme override without touching widget code.
    let mut ocaso = Theme::for_variant(ThemeVariant::Dark)
        .with_accent(AccentColor::from_rgb(0xE8, 0x8D, 0x55));
    ocaso.palette.surfaces.window = ThemeColor::rgb(0x1E, 0x1B, 0x24);
    ocaso.palette.surfaces.popup = ThemeColor::rgb(0x2A, 0x24, 0x33);
    ocaso.palette.borders.default = ThemeColor::rgb(0x6D, 0x5A, 0x7A);
    set_theme(ocaso.clone());
    let ocaso_combo = ComboBoxStyle::current();
    assert_eq!(ocaso_combo.popup_bg, RgbaPixel::new(0x2A, 0x24, 0x33, 255));
    assert_eq!(ocaso_combo.field_border_focus, RgbaPixel::new(0xE8, 0x8D, 0x55, 255));
    let g_ocaso = build_gallery(ocaso, false);
    let ocaso_surf = g_ocaso.window.render_offscreen_surface(680, 620, ScaleFactor::new(1, 1).unwrap()).unwrap();
    assert_ne!(dark_surf.pixels(), ocaso_surf.pixels());

    // GPU GpuDrawList op generation and partial clipped repaint parity.
    reset_globals();
    let g = build_gallery(Theme::light(), false);
    g.style_group.set_selected(1).unwrap();
    g.editable_combo.open_popup().unwrap();
    allocate_window(&g.window, 680, 620);

    let dims = PixelDimensions::new(680, 620).unwrap();
    let target_closed = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let gpu_closed = Rc::new(RefCell::new(GpuDrawList::new(dims.width(), dims.height(), dims.bounds())));
    g.editable_combo.close_popup().unwrap();
    let closed_ctx = WidgetDrawContext::new(target_closed, dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(gpu_closed.clone());
    g.window.widget().draw_checked(&closed_ctx).unwrap();
    let closed_ops = gpu_closed.borrow().ops.len();

    g.editable_combo.open_popup().unwrap();
    let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(dims.width(), dims.height(), dims.bounds())));
    let gpu_ctx = WidgetDrawContext::new(target, dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(gpu_list.clone());
    g.window.widget().draw_checked(&gpu_ctx).unwrap();
    let open_ops = gpu_list.borrow().ops.len();
    assert!(
        open_ops >= 10 && open_ops > closed_ops,
        "GPU draw list must receive vector batches for frames, radios, combos, and popup (closed {closed_ops}, open {open_ops})"
    );

    // Partial clipped repaint matches full redraw pixel-for-pixel inside clip rect.
    let full = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let full_ctx = WidgetDrawContext::new(full.clone(), dims.bounds()).with_direct_surface(true);
    g.window.widget().draw_checked(&full_ctx).unwrap();

    let clip = PixelRect::new(40, 140, 420, 320).unwrap();
    let partial = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let partial_ctx = WidgetDrawContext::new(partial.clone(), clip).with_direct_surface(true);
    g.window.widget().draw_checked(&partial_ctx).unwrap();

    let fb = full.borrow();
    let pb = partial.borrow();
    for y in clip.y() as u32..clip.bottom() as u32 {
        for x in clip.x() as u32..clip.right() as u32 {
            assert_eq!(pb.pixel(x, y), fb.pixel(x, y), "partial repaint mismatch at ({x},{y})");
        }
    }
    assert!(g.window.widget().attached_frame_clock().is_none(), "zero idle timers at rest");
}

// ============================================================================
// 7. Native PNG captures at 100%, 125%, 150%, 175%, 200% + Popup + Narrow + Dark
// ============================================================================

#[test]
fn render_native_gallery_captures_all_scales_and_zoom_crops() {
    reset_globals();
    for (tag, scale) in [
        ("100", ScaleFactor::new(1, 1).unwrap()),
        ("125", ScaleFactor::new(5, 4).unwrap()),
        ("150", ScaleFactor::new(3, 2).unwrap()),
        ("175", ScaleFactor::new(7, 4).unwrap()),
        ("200", ScaleFactor::new(2, 1).unwrap()),
    ] {
        let g = build_gallery(Theme::light(), false);
        let surf = g.window.render_offscreen_surface(680, 620, scale).expect("render wide gallery");
        assert_eq!(surf.pixel(0, 0).unwrap().alpha, 0, "rounded window corner transparent");
        save_capture_if_requested(&format!("hextk_classic_widgets_{tag}"), &surf);

        if tag == "200" {
            // Save 3x zoom crop of Etched frame bottom-left corner for visual audit.
            let etched_bb = g.sample_frames[3].snapshot().allocation.unwrap().border_box;
            let cx = ((etched_bb.x - 4).max(0) * 2) as u32;
            let cy = ((etched_bb.y + etched_bb.height - 20).max(0) * 2) as u32;
            let zoom_corner = crop_surface_zoom(&surf, cx, cy, 48, 48, 3);
            save_capture_if_requested("hextk_classic_widgets_zoom_etched_corner_200", &zoom_corner);
        }
    }

    // Popup view (matching 02-popup.png: Raised frames, Center captions, Editable 150% open upward).
    let scale_200 = ScaleFactor::new(2, 1).unwrap();
    let g_pop = build_gallery(Theme::light(), false);
    g_pop.style_group.set_selected(1).unwrap();
    g_pop.position_group.set_selected(1).unwrap();
    g_pop.standard_combo.set_active(Some(1)).unwrap();
    g_pop.icon_combo.set_active(Some(2)).unwrap();
    g_pop.editable_combo.set_active(Some(3)).unwrap();
    g_pop.editable_combo.open_popup().unwrap();
    let s_pop = g_pop.window.render_offscreen_surface(680, 620, scale_200).expect("render popup");
    assert_eq!(g_pop.editable_combo.popup_placement().unwrap().direction, ComboPopupDirection::Above);
    save_capture_if_requested("hextk_classic_widgets_popup_200", &s_pop);

    // Save 2x zoom crop of Raised frame centered caption gap for visual audit.
    let raised_bb = g_pop.style_group.frame().snapshot().allocation.unwrap().border_box;
    let rx = ((raised_bb.x - 4).max(0) * 2) as u32;
    let ry = ((raised_bb.y - 16).max(0) * 2) as u32;
    let rw = ((raised_bb.width + 8).min(340) * 2) as u32;
    let zoom_caption = crop_surface_zoom(&s_pop, rx, ry, rw, 56, 2);
    save_capture_if_requested("hextk_classic_widgets_zoom_raised_caption_200", &zoom_caption);

    // Narrow layout & narrow popup (matching 03-narrow.png and 04-narrow-popup.png).
    let g_narrow = build_gallery(Theme::light(), true);
    let s_narrow = g_narrow.window.render_offscreen_surface(320, 820, scale_200).expect("render narrow");
    save_capture_if_requested("hextk_classic_widgets_narrow_200", &s_narrow);

    g_narrow.style_group.set_selected(1).unwrap();
    g_narrow.position_group.set_selected(1).unwrap();
    g_narrow.icon_combo.set_active(Some(2)).unwrap();
    g_narrow.editable_combo.set_active(Some(3)).unwrap();
    g_narrow.editable_combo.open_popup().unwrap();
    let s_narrow_pop = g_narrow.window.render_offscreen_surface(320, 820, scale_200).expect("render narrow popup");
    save_capture_if_requested("hextk_classic_widgets_narrow_popup_200", &s_narrow_pop);

    // Classic Dark gallery capture.
    set_theme(Theme::dark());
    let g_dark = build_gallery(Theme::dark(), false);
    let s_dark = g_dark.window.render_offscreen_surface(680, 620, scale_200).expect("render dark");
    save_capture_if_requested("hextk_classic_widgets_dark_200", &s_dark);

    // Check buttons gallery captures (regular, all-selected, narrow, dark, multi-scale).
    set_theme(Theme::light());
    let (win_chk, master_chk, _folders, _eng_chk) = build_check_gallery(Theme::light(), false);
    for (tag, scale) in [
        ("100", ScaleFactor::new(1, 1).unwrap()),
        ("125", ScaleFactor::new(5, 4).unwrap()),
        ("150", ScaleFactor::new(3, 2).unwrap()),
        ("175", ScaleFactor::new(7, 4).unwrap()),
        ("200", ScaleFactor::new(2, 1).unwrap()),
    ] {
        let sc = win_chk.render_offscreen_surface(640, 390, scale).expect("render check gallery");
        assert_eq!(sc.pixel(0, 0).unwrap().alpha, 0);
        save_capture_if_requested(&format!("hextk_check_buttons_{tag}"), &sc);
    }

    master_chk.activate().unwrap();
    let sc_sel = win_chk.render_offscreen_surface(640, 390, scale_200).expect("render check all selected");
    save_capture_if_requested("hextk_check_buttons_selected_200", &sc_sel);

    let (win_chk_n, _, _, _eng_chk_n) = build_check_gallery(Theme::light(), true);
    let sc_n = win_chk_n.render_offscreen_surface(320, 640, scale_200).expect("render check narrow");
    save_capture_if_requested("hextk_check_buttons_narrow_200", &sc_n);

    set_theme(Theme::dark());
    let (win_chk_d, _, _, _eng_chk_d) = build_check_gallery(Theme::dark(), false);
    let sc_d = win_chk_d.render_offscreen_surface(640, 390, scale_200).expect("render check dark");
    save_capture_if_requested("hextk_check_buttons_dark_200", &sc_d);
    reset_globals();
}

fn build_check_gallery(
    theme: Theme,
    narrow: bool,
) -> (Window, CheckButton, [CheckButton; 3], StyleEngine) {
    let win = new_decorated_window("Check buttons");
    let root = WidgetBox::new(BoxOrientation::Vertical, if narrow { 18 } else { 22 });
    let pad_h = if narrow { 18 } else { 28 };
    root.widget().set_margin_start(pad_h);
    root.widget().set_margin_end(pad_h);
    root.widget().set_margin_top(if narrow { 16 } else { 20 });
    root.widget().set_margin_bottom(if narrow { 20 } else { 24 });
    root.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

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

    let syncing = Rc::new(Cell::new(false));
    let sync_master = {
        let master = select_all.clone();
        let children = folders.clone();
        let syncing = syncing.clone();
        Rc::new(move || {
            if syncing.get() { return; }
            syncing.set(true);
            let n = children.iter().filter(|c| c.is_active()).count();
            match n {
                0 => { let _ = master.set_inconsistent(false); let _ = master.set_active(false); }
                k if k == children.len() => { let _ = master.set_inconsistent(false); let _ = master.set_active(true); }
                _ => { let _ = master.set_active(false); let _ = master.set_inconsistent(true); }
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
            if syncing.get() { return; }
            syncing.set(true);
            let target = change.current;
            for c in &children {
                let _ = c.set_active(target);
            }
            syncing.set(false);
        });
    }

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let engine = attach_theme(&win, theme);
    (win, select_all, folders, engine)
}

// ============================================================================
// 8. Check Button states, mixed resolution, folder sync, a11y & animations
// ============================================================================

#[test]
fn check_button_states_mixed_sync_icons_accessibility_and_animations() {
    reset_globals();

    // 6 state combinations (enabled/disabled x empty/checked/mixed) render distinctly.
    let render_check = |checked: bool, mixed: bool, enabled: bool, hovered: bool, focused: bool| -> Vec<RgbaPixel> {
        set_motion_settings(MotionSettings::reduced());
        let win = new_decorated_window("Check state");
        let cb = CheckButton::new("Show thumbnails");
        cb.widget().set_margin_start(16);
        cb.widget().set_margin_top(12);
        if checked { cb.set_active(true).unwrap(); }
        if mixed { cb.set_inconsistent(true).unwrap(); }
        cb.widget().set_sensitive(enabled).unwrap();
        win.set_child(Some(&OwnedWidget::new(cb.clone()))).unwrap();
        let _eng = attach_theme(&win, Theme::light());
        if hovered { cb.set_hovered(true); }
        if focused { let _ = cb.widget().grab_focus(); }
        win.render_offscreen_surface(220, 96, ScaleFactor::new(1, 1).unwrap())
            .unwrap()
            .pixels()
            .to_vec()
    };

    let e_empty = render_check(false, false, true, false, false);
    let e_checked = render_check(true, false, true, false, false);
    let e_mixed = render_check(false, true, true, false, false);
    let e_hover = render_check(false, false, true, true, false);
    let e_focus = render_check(false, false, true, false, true);
    let d_empty = render_check(false, false, false, false, false);
    let d_checked = render_check(true, false, false, false, false);
    let d_mixed = render_check(false, true, false, false, false);

    assert_ne!(e_empty, e_checked);
    assert_ne!(e_checked, e_mixed, "mixed dash and checkmark must be visually distinct");
    assert_ne!(e_empty, e_hover);
    assert_ne!(e_empty, e_focus);
    assert_ne!(d_empty, d_checked);
    assert_ne!(d_checked, d_mixed);
    assert_ne!(e_checked, d_checked);

    // Mixed resolves to checked on activation; ordinary clicks toggle two states; single event per change.
    set_motion_settings(MotionSettings::full());
    let cb = CheckButton::new("Include subfolders");
    cb.widget().show().unwrap();
    let toggles = Rc::new(Cell::new(0usize));
    let t_cb = toggles.clone();
    cb.connect_toggled(move |_| t_cb.set(t_cb.get() + 1)).unwrap();

    cb.set_inconsistent(true).unwrap();
    assert_eq!(cb.widget().get_accessible().unwrap().get_role(), AccessibleRole::CHECK_BOX);
    assert_eq!(cb.widget().get_accessible().unwrap().get_value().as_deref(), Some("mixed"));
    cb.activate().unwrap();
    assert!(!cb.is_inconsistent(), "activating mixed check must clear mixed state");
    assert!(cb.is_active(), "activating mixed check must resolve to checked");
    assert_eq!(toggles.get(), 1);
    assert_eq!(cb.widget().get_accessible().unwrap().get_value().as_deref(), Some("checked"));

    // Ordinary click toggles checked -> unchecked -> checked (never re-enters mixed).
    cb.activate().unwrap();
    assert!(!cb.is_active() && !cb.is_inconsistent());
    assert_eq!(toggles.get(), 2);
    assert_eq!(cb.widget().get_accessible().unwrap().get_value().as_deref(), Some("unchecked"));

    // Disabled preserves state and suppresses activation.
    cb.set_active(true).unwrap();
    cb.widget().set_sensitive(false).unwrap();
    let count_before = toggles.get();
    cb.activate().unwrap();
    assert!(cb.is_active());
    assert_eq!(toggles.get(), count_before);

    // Parent/child folder synchronization through partial -> full -> empty -> partial.
    let (win, master, folders, _eng) = build_check_gallery(Theme::light(), false);
    win.widget().show_all().unwrap();
    assert!(master.is_inconsistent());
    master.activate().unwrap();
    assert!(master.is_active() && !master.is_inconsistent());
    assert!(folders.iter().all(|f| f.is_active()));
    master.activate().unwrap();
    assert!(!master.is_active() && !master.is_inconsistent());
    assert!(folders.iter().all(|f| !f.is_active()));
    folders[0].activate().unwrap();
    assert!(master.is_inconsistent());
    assert_eq!(folders.iter().filter(|f| f.is_active()).count(), 1);

    // Touch target >= 44 px and standard >= 33 px + RTL + animations & zero idle wakeups.
    allocate_window(&win, 640, 390);
    assert!(folders[0].widget().get_preferred_height().unwrap().minimum >= CHECK_ROW_MIN_HEIGHT_PX as i32);
    folders[0].set_touch_target(true);
    assert!(folders[0].widget().get_preferred_height().unwrap().minimum >= CHECK_TOUCH_TARGET_PX as i32);
    folders[0].widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    assert!(folders[0].step_transitions(50.0) || !folders[0].is_animating());
    assert!(!folders[0].step_transitions(250.0));
    assert!(!folders[0].is_animating());
    assert!(win.widget().attached_frame_clock().is_none());

    // GPU draw list receives Window + Frame + CheckButton + Folder Icon batches.
    allocate_window(&win, 640, 390);
    let dims = PixelDimensions::new(640, 390).unwrap();
    let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(dims.width(), dims.height(), dims.bounds())));
    let gpu_ctx = WidgetDrawContext::new(target, dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(gpu_list.clone());
    win.widget().draw_checked(&gpu_ctx).unwrap();
    let win_ops = gpu_list.borrow().ops.len();
    folders[0].widget().draw_checked(&gpu_ctx).unwrap();
    let total_ops = gpu_list.borrow().ops.len();
    assert!(
        win_ops >= 1 && total_ops > win_ops,
        "GPU draw list must receive CheckButton + icon + frame batches (win {win_ops}, total {total_ops})"
    );
    reset_globals();
}
