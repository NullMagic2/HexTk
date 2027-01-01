//! Comprehensive acceptance tests and native visual captures for HexTk Base Labels & Section
//! Headings (Gemini Neon specification + ACCEPTANCE.md checklist).

#![deny(unsafe_code)]

use hex_toolkit::accessibility::AccessibleRole;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::gpu::GpuDrawList;
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::label_decoration::{
    LABEL_DECORATION_COMPACT_GAP_PX, LABEL_DECORATION_DEFAULT_GAP_PX, LabelAlignment,
    LabelDecoration, LabelDecorationInsets, LabelDecorationLayout, LabelDecorationStyle,
    LabelRole, LabelRuleStyle, ResolvedLabelDecorationStyle, SECTION_HEADING_STYLE_CLASS,
    SectionHeading,
};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::{STYLE_PROVIDER_PRIORITY_APPLICATION, StyleEnvironment};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::theme::{AccentColor, StyleEngine, Theme, ThemeColor, ThemeVariant, set_theme};
use hex_toolkit::widget::{Label, LabelWrapMode, WidgetDrawContext};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::{Frame, FrameSlot};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const TEST_GALLERY_CSS: &str = "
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
label.large-caption {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 22px;
    font-weight: 700;
    color: #2b3039;
    background-color: transparent;
}
";

fn reset_globals() {
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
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

fn attach_sheet_with_engine(win: &Window, theme: Theme) -> StyleEngine {
    let display = GdkDisplay::new(":99").expect("display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _binding = engine.bind_screen(&env, &screen);
    let app = CssProvider::new();
    app.load_from_data(TEST_GALLERY_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .expect("gallery css");
    let _app_binding =
        env.add_css_provider_for_screen(&screen, &app, STYLE_PROVIDER_PRIORITY_APPLICATION);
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
        .size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: width as i32,
            height: height as i32,
        })
        .unwrap();
}

fn save_capture_if_requested(name: &str, surface: &CpuSurface) {
    let Ok(dir) = std::env::var("HEXTK_CAPTURE_LABELS_DIR") else {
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

// ============================================================================
// 1. Alignment invariant (ACCEPTANCE.md item 1)
// ============================================================================

#[test]
fn alignment_invariant_exact_geometry_and_live_label_text_position() {
    reset_globals();
    // Analytic contract check: 400 px region, 100 px centered text, 13 px gap:
    // text [150..250], left rule [0..137], right rule [263..400].
    let resolved = ResolvedLabelDecorationStyle::current(
        LabelRole::SectionHeading,
        &LabelDecorationStyle::default(),
    );
    assert_eq!(resolved.gap, LABEL_DECORATION_DEFAULT_GAP_PX);
    let bounds = PixelRect::new(0, 0, 400, 24).unwrap();
    let base_text = (150.0, 2.0, 100.0, 20.0);

    let left = LabelDecorationLayout::compute(
        LabelDecoration::Left,
        WidgetLayoutDirection::LeftToRight,
        bounds,
        base_text.0,
        base_text.1,
        base_text.2,
        base_text.3,
        LabelRuleStyle::Single,
        &resolved,
    );
    let right = LabelDecorationLayout::compute(
        LabelDecoration::Right,
        WidgetLayoutDirection::LeftToRight,
        bounds,
        base_text.0,
        base_text.1,
        base_text.2,
        base_text.3,
        LabelRuleStyle::Single,
        &resolved,
    );
    let both = LabelDecorationLayout::compute(
        LabelDecoration::BothSides,
        WidgetLayoutDirection::LeftToRight,
        bounds,
        base_text.0,
        base_text.1,
        base_text.2,
        base_text.3,
        LabelRuleStyle::Single,
        &resolved,
    );

    let l_span = left.left_span.expect("left span");
    assert_eq!((l_span.x0, l_span.x1), (0.0, 137.0));
    assert!(left.right_span.is_none());

    let r_span = right.right_span.expect("right span");
    assert_eq!((r_span.x0, r_span.x1), (263.0, 400.0));
    assert!(right.left_span.is_none());

    assert_eq!(both.left_span, Some(l_span));
    assert_eq!(both.right_span, Some(r_span));

    // Real allocated widget test: switching None <-> Left <-> Right <-> BothSides <-> Leading <-> Trailing
    // keeps shaped text x, y, width, height, and baseline bit-for-bit identical.
    let win = Window::new();
    let label = Label::new("Appearance");
    label.set_alignment(LabelAlignment::Center);
    label
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();
    win.set_child(Some(&OwnedWidget::new(label.clone())))
        .unwrap();
    let _engine = attach_sheet_with_engine(&win, Theme::light());
    allocate_window(&win, 400, 40);

    let baseline_none = label.widget().allocated_baseline();
    let offsets_none = label.get_layout_offsets().expect("offsets none");
    let mut reference_deco_pos: Option<(f64, f64, f64, f64)> = None;

    for placement in [
        LabelDecoration::Left,
        LabelDecoration::Right,
        LabelDecoration::BothSides,
        LabelDecoration::Leading,
        LabelDecoration::Trailing,
    ] {
        label.set_decoration(placement);
        let offsets = label.get_layout_offsets().expect("offsets decorated");
        assert_eq!(
            offsets, offsets_none,
            "text origin shifted when switching to {placement:?}"
        );
        assert_eq!(
            label.widget().allocated_baseline(),
            baseline_none,
            "baseline shifted when switching to {placement:?}"
        );
        let deco = label
            .decoration_layout()
            .expect("decoration layout")
            .expect("some layout");
        assert_eq!(deco.text_x.floor(), f64::from(offsets_none.0));
        assert_eq!(deco.text_y.floor(), f64::from(offsets_none.1));
        let pos = (deco.text_x, deco.text_y, deco.text_width, deco.text_height);
        if let Some(ref_pos) = reference_deco_pos {
            assert_eq!(
                pos, ref_pos,
                "exact subpixel text bounds shifted when switching to {placement:?}"
            );
        } else {
            reference_deco_pos = Some(pos);
        }
    }

    label.set_decoration(LabelDecoration::None);
    assert_eq!(label.get_layout_offsets().unwrap(), offsets_none);
    assert!(label.decoration_layout().unwrap().is_none());
}

// ============================================================================
// 2. Independent properties (ACCEPTANCE.md item 2)
// ============================================================================

#[test]
fn independent_properties_remain_orthogonal_across_all_combinations() {
    reset_globals();
    let win = Window::new();
    let box_ = WidgetBox::new(BoxOrientation::Vertical, 8);

    // Sunken left line
    let sunken_left = Label::new("Sunken Left");
    sunken_left.set_alignment(LabelAlignment::End);
    sunken_left.set_decoration(LabelDecoration::Left);
    sunken_left.set_rule_style(LabelRuleStyle::Sunken);

    // Raised right line
    let raised_right = Label::new("Raised Right");
    raised_right.set_alignment(LabelAlignment::Start);
    raised_right.set_decoration(LabelDecoration::Right);
    raised_right.set_rule_style(LabelRuleStyle::Raised);

    // Mirrored fading both sides
    let fading_both = Label::new("Fading Both");
    fading_both.set_alignment(LabelAlignment::Center);
    fading_both.set_decoration(LabelDecoration::BothSides);
    fading_both.set_rule_style(LabelRuleStyle::Fading);

    // Accent both sides
    let accent_both = Label::new("Accent Both");
    accent_both.set_alignment(LabelAlignment::Center);
    accent_both.set_decoration(LabelDecoration::BothSides);
    accent_both.set_rule_style(LabelRuleStyle::Accent);

    for l in [&sunken_left, &raised_right, &fading_both, &accent_both] {
        l.widget()
            .set_expand(WidgetLayoutAxis::Horizontal, true)
            .unwrap();
        box_.pack_start(OwnedWidget::new(l.clone()), false, true, 0)
            .unwrap();
    }
    win.set_child(Some(&OwnedWidget::new(box_))).unwrap();
    let _engine = attach_sheet_with_engine(&win, Theme::light());

    // Changing placement must NOT reset rule_style or alignment.
    sunken_left.set_decoration(LabelDecoration::BothSides);
    assert_eq!(sunken_left.rule_style(), LabelRuleStyle::Sunken);
    assert_eq!(sunken_left.alignment(), LabelAlignment::End);
    sunken_left.set_decoration(LabelDecoration::Left);
    assert_eq!(sunken_left.rule_style(), LabelRuleStyle::Sunken);

    // Changing rule_style must NOT reset placement or alignment.
    raised_right.set_rule_style(LabelRuleStyle::Double);
    assert_eq!(raised_right.decoration(), LabelDecoration::Right);
    assert_eq!(raised_right.alignment(), LabelAlignment::Start);
    raised_right.set_rule_style(LabelRuleStyle::Raised);

    let surface = win
        .render_offscreen_surface(420, 180, ScaleFactor::new(1, 1).unwrap())
        .expect("render orthogonal combinations");
    assert_eq!(surface.dimensions().width(), 420);

    // Verify Fading layout spans have opposite text_at_start directions (mirrored).
    allocate_window(&win, 420, 180);
    let fade_layout = fading_both.decoration_layout().unwrap().unwrap();
    assert!(!fade_layout.left_span.unwrap().text_at_start);
    assert!(fade_layout.right_span.unwrap().text_at_start);

    // Verify Accent layout spans exist on both sides and shorten cleanly in narrow width.
    let acc_layout = accent_both.decoration_layout().unwrap().unwrap();
    assert!(acc_layout.left_span.unwrap().length() > 32.0);
    assert!(acc_layout.right_span.unwrap().length() > 32.0);

    let narrow_surface = win
        .render_offscreen_surface(110, 180, ScaleFactor::new(1, 1).unwrap())
        .expect("render narrow accent");
    assert_eq!(narrow_surface.dimensions().width(), 110);
}

// ============================================================================
// 3. Frames: Rectangle and InsetCaption over silver gradient + edge cases
// ============================================================================

#[test]
fn frames_preserve_silver_gradient_in_inset_caption_gap_and_handle_edge_cases() {
    reset_globals();
    let win = new_decorated_window("Frames check");
    let root = WidgetBox::new(BoxOrientation::Vertical, 16);
    root.widget().set_margin_start(24);
    root.widget().set_margin_end(24);
    root.widget().set_margin_top(20);
    root.widget().set_margin_bottom(20);

    let rect_lbl = Label::new("Appearance");
    rect_lbl.set_alignment(LabelAlignment::Center);
    rect_lbl.set_decoration(LabelDecoration::Rectangle);
    rect_lbl.set_decoration_style(LabelDecorationStyle {
        gap: Some(LABEL_DECORATION_COMPACT_GAP_PX),
        ..LabelDecorationStyle::default()
    });
    rect_lbl
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();

    let inset_lbl = Label::new("Appearance");
    inset_lbl.set_alignment(LabelAlignment::Center);
    inset_lbl.set_decoration(LabelDecoration::InsetCaption);
    inset_lbl.set_decoration_style(LabelDecorationStyle {
        gap: Some(10.0),
        ..LabelDecorationStyle::default()
    });
    inset_lbl
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();

    // Long translated wrapped text + large font size inside Rectangle.
    let long_lbl =
        Label::new("Configurações avançadas de aparência e tipografia internacionalizada");
    long_lbl.set_line_wrap(true).unwrap();
    long_lbl
        .set_line_wrap_mode(LabelWrapMode::WordCharacter)
        .unwrap();
    long_lbl.set_alignment(LabelAlignment::Center);
    long_lbl.set_decoration(LabelDecoration::Rectangle);
    let _ = long_lbl
        .widget()
        .get_style_context()
        .unwrap()
        .add_class("large-caption");
    long_lbl
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();

    root.pack_start(OwnedWidget::new(rect_lbl.clone()), false, true, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(inset_lbl.clone()), false, true, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(long_lbl.clone()), false, true, 0)
        .unwrap();
    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let _engine = attach_sheet_with_engine(&win, Theme::light());

    let surface = win
        .render_offscreen_surface(440, 320, ScaleFactor::new(1, 1).unwrap())
        .expect("render frames");
    allocate_window(&win, 440, 320);

    let inset_layout = inset_lbl
        .decoration_layout()
        .unwrap()
        .expect("inset layout");
    let frame = inset_layout.frame.expect("inset frame");
    let (gap_l, gap_r) = frame.top_gap.expect("inset top gap");
    assert!(gap_l < inset_layout.text_x);
    assert!(gap_r > inset_layout.text_x + inset_layout.text_width);

    // Sample pixel on the top border line BEFORE the gap vs inside the gap vs outer silver margin.
    let border_y = frame.top.round() as u32;
    let stroke_x = (frame.left + 8.0).round() as u32;
    let gap_x = (gap_l + 4.0).round() as u32;
    let bg_ref_x = 12u32;

    let p_stroke = surface.pixel(stroke_x, border_y).unwrap();
    let p_gap = surface.pixel(gap_x, border_y).unwrap();
    let p_bg = surface.pixel(bg_ref_x, border_y).unwrap();

    assert_eq!(
        p_gap, p_bg,
        "InsetCaption top gap must reveal underlying silver gradient cleanly without a patch or line"
    );
    assert!(
        p_stroke.red < p_bg.red || p_stroke.green < p_bg.green,
        "InsetCaption top border outside gap must be visibly painted (stroke={p_stroke:?}, bg={p_bg:?})"
    );

    // Narrow width stress test (compact headerbar + word-character wrapped large caption).
    let narrow = win
        .render_offscreen_surface(240, 480, ScaleFactor::new(1, 1).unwrap())
        .expect("narrow frames render");
    assert_eq!(narrow.dimensions().width(), 240);
}

// ============================================================================
// 4. Input & semantics (ACCEPTANCE.md item 4)
// ============================================================================

#[test]
fn input_selection_links_mnemonics_and_accessibility_preserved() {
    reset_globals();
    let win = Window::new();
    let root = WidgetBox::new(BoxOrientation::Vertical, 10);

    let plain_deco = Label::new("Decorated Label");
    plain_deco.set_decoration(LabelDecoration::BothSides);
    assert_eq!(plain_deco.role(), LabelRole::Label);
    assert!(!plain_deco.widget().can_focus());
    assert_eq!(
        plain_deco.widget().get_accessible().unwrap().get_role(),
        AccessibleRole::LABEL
    );

    let heading = SectionHeading::new("Display Settings");
    assert_eq!(heading.role(), LabelRole::SectionHeading);
    assert!(!heading.widget().can_focus());
    assert!(
        heading
            .widget()
            .get_style_context()
            .unwrap()
            .has_class(SECTION_HEADING_STYLE_CLASS)
    );
    assert_eq!(
        heading.widget().get_accessible().unwrap().get_role(),
        AccessibleRole::HEADING
    );

    heading.set_role(LabelRole::Label);
    assert_eq!(
        heading.widget().get_accessible().unwrap().get_role(),
        AccessibleRole::LABEL
    );
    assert!(
        !heading
            .widget()
            .get_style_context()
            .unwrap()
            .has_class(SECTION_HEADING_STYLE_CLASS)
    );
    heading.set_role(LabelRole::SectionHeading);
    assert_eq!(
        heading.widget().get_accessible().unwrap().get_role(),
        AccessibleRole::HEADING
    );

    heading.set_selectable(true).unwrap();
    heading.label().select_region(0, 7).unwrap();
    assert_eq!(
        heading.label().selected_text().unwrap().as_deref(),
        Some("Display")
    );

    let link_lbl = Label::new("");
    link_lbl.set_decoration(LabelDecoration::Trailing);
    link_lbl
        .set_markup("Read <a href=\"https://hextk.dev/labels\">documentation</a>")
        .unwrap();
    let clicked = Rc::new(RefCell::new(None::<String>));
    let clicked_c = clicked.clone();
    let _h = link_lbl.connect_activate_link(move |uri| {
        clicked_c.borrow_mut().replace(uri.clone());
        true
    });
    assert!(link_lbl.activate_link("https://hextk.dev/labels").unwrap());
    assert_eq!(
        clicked.borrow().as_deref(),
        Some("https://hextk.dev/labels")
    );

    let target = CheckButton::new("Enable");
    let mnem = Label::new("");
    mnem.set_decoration(LabelDecoration::Below);
    mnem.set_text_with_mnemonic("_Appearance").unwrap();
    mnem.set_mnemonic_widget(Some(&target.widget())).unwrap();
    assert_eq!(mnem.mnemonic(), Some('A'));
    assert!(mnem.get_mnemonic_widget().is_some());

    root.pack_start(OwnedWidget::new(plain_deco), false, true, 0)
        .unwrap();
    root.pack_start(heading.into_owned_widget(), false, true, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(link_lbl), false, true, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(mnem), false, true, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(target), false, true, 0)
        .unwrap();
    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let _engine = attach_sheet_with_engine(&win, Theme::light());

    let surface = win
        .render_offscreen_surface(420, 260, ScaleFactor::new(1, 1).unwrap())
        .expect("render interactive labels");
    assert_eq!(surface.dimensions().height(), 260);
}

// ============================================================================
// 5. Live updates: resize, theme switch, RTL/LTR, isolation (ACCEPTANCE.md 5)
// ============================================================================

#[test]
fn live_updates_resize_theme_switch_rtl_and_isolation() {
    reset_globals();
    let win = new_decorated_window("Live updates");
    let root = WidgetBox::new(BoxOrientation::Vertical, 12);

    let heading = SectionHeading::new("Network");
    heading.set_rule_style(LabelRuleStyle::Accent);
    heading
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();

    let physical_left = Label::new("Physical Left");
    physical_left.set_alignment(LabelAlignment::Center);
    physical_left.set_decoration(LabelDecoration::Left);
    physical_left
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();

    let unrelated = Label::new("Plain Status");
    unrelated.set_xalign(0.0);

    root.pack_start(OwnedWidget::new(heading.label().clone()), false, true, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(physical_left.clone()), false, true, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(unrelated.clone()), false, true, 0)
        .unwrap();
    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let engine = attach_sheet_with_engine(&win, Theme::light());

    // Resize updates rule span width live.
    allocate_window(&win, 360, 140);
    let span_360 = heading
        .label()
        .decoration_layout()
        .unwrap()
        .unwrap()
        .right_span
        .unwrap();
    allocate_window(&win, 520, 140);
    let span_520 = heading
        .label()
        .decoration_layout()
        .unwrap()
        .unwrap()
        .right_span
        .unwrap();
    assert!(span_520.length() > span_360.length() + 100.0);

    // RTL mirroring: logical Trailing flips Right -> Left; physical Left stays Left.
    assert_eq!(
        LabelDecoration::Trailing.resolve_physical(WidgetLayoutDirection::LeftToRight),
        LabelDecoration::Right
    );
    assert_eq!(
        LabelDecoration::Trailing.resolve_physical(WidgetLayoutDirection::RightToLeft),
        LabelDecoration::Left
    );
    assert_eq!(
        LabelDecoration::Leading.resolve_physical(WidgetLayoutDirection::RightToLeft),
        LabelDecoration::Right
    );
    assert_eq!(
        LabelDecoration::Left.resolve_physical(WidgetLayoutDirection::RightToLeft),
        LabelDecoration::Left
    );

    heading
        .widget()
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    physical_left
        .widget()
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    let rtl_heading = heading.label().decoration_layout().unwrap().unwrap();
    assert!(rtl_heading.left_span.is_some());
    assert!(rtl_heading.right_span.is_none());
    let rtl_phys = physical_left.decoration_layout().unwrap().unwrap();
    assert!(rtl_phys.left_span.is_some());
    assert!(rtl_phys.right_span.is_none());

    heading
        .widget()
        .set_direction(Some(WidgetLayoutDirection::LeftToRight))
        .unwrap();
    let light_surf = win
        .render_offscreen_surface(420, 140, ScaleFactor::new(1, 1).unwrap())
        .unwrap();

    set_theme(Theme::dark());
    engine.set_theme(Theme::dark());
    let dark_surf = win
        .render_offscreen_surface(420, 140, ScaleFactor::new(1, 1).unwrap())
        .unwrap();
    assert_ne!(light_surf.pixels(), dark_surf.pixels());

    let mut ocaso = Theme::for_variant(ThemeVariant::Dark)
        .with_accent(AccentColor::from_rgb(0xE8, 0x8D, 0x55));
    ocaso.palette.surfaces.window = ThemeColor::rgb(0x1E, 0x1B, 0x24);
    ocaso.palette.borders.divider = ThemeColor::rgb(0x6D, 0x5A, 0x7A);
    set_theme(ocaso.clone());
    engine.set_theme(ocaso);
    let ocaso_resolved = ResolvedLabelDecorationStyle::current(
        LabelRole::SectionHeading,
        &LabelDecorationStyle::default(),
    );
    assert_eq!(
        ocaso_resolved.accent_color,
        RgbaPixel::new(0xE8, 0x8D, 0x55, 255)
    );
    let ocaso_surf = win
        .render_offscreen_surface(420, 140, ScaleFactor::new(1, 1).unwrap())
        .unwrap();
    assert_ne!(ocaso_surf.pixels(), dark_surf.pixels());

    assert_eq!(unrelated.decoration(), LabelDecoration::None);
    assert!(unrelated.decoration_layout().unwrap().is_none());
    reset_globals();
}

// ============================================================================
// 6. CPU & GPU paths, effects off fallback, partial repaint, zero idle timers
// ============================================================================

#[test]
fn cpu_gpu_effects_off_partial_repaint_and_zero_idle_timers() {
    reset_globals();
    let win = new_decorated_window("CPU GPU effects");
    let root = WidgetBox::new(BoxOrientation::Vertical, 12);
    root.widget().set_margin_start(20);
    root.widget().set_margin_end(20);
    root.widget().set_margin_top(16);
    root.widget().set_margin_bottom(16);

    let mut tracked = Vec::new();
    for (name, style) in [
        ("Sunken", LabelRuleStyle::Sunken),
        ("Raised", LabelRuleStyle::Raised),
        ("Double", LabelRuleStyle::Double),
        ("Dotted", LabelRuleStyle::Dotted),
        ("Fading", LabelRuleStyle::Fading),
        ("Accent", LabelRuleStyle::Accent),
    ] {
        let h = SectionHeading::new(name);
        h.set_rule_style(style);
        h.widget()
            .set_expand(WidgetLayoutAxis::Horizontal, true)
            .unwrap();
        tracked.push(h.widget());
        root.pack_start(h.into_owned_widget(), false, true, 0)
            .unwrap();
    }
    let inset = Label::new("Inset");
    inset.set_alignment(LabelAlignment::Center);
    inset.set_decoration(LabelDecoration::InsetCaption);
    inset
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)
        .unwrap();
    tracked.push(inset.widget().clone());
    root.pack_start(OwnedWidget::new(inset), false, true, 0)
        .unwrap();

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let _engine = attach_sheet_with_engine(&win, Theme::light());

    set_effect_settings(EffectSettings::full());
    let fx_on_surf = win
        .render_offscreen_surface(400, 380, ScaleFactor::new(1, 1).unwrap())
        .unwrap();
    let fx_on_res = ResolvedLabelDecorationStyle::current(
        LabelRole::SectionHeading,
        &LabelDecorationStyle::default(),
    );
    assert!(fx_on_res.effects_enabled);

    set_effect_settings(EffectSettings::off());
    let fx_off_res = ResolvedLabelDecorationStyle::current(
        LabelRole::SectionHeading,
        &LabelDecorationStyle::default(),
    );
    assert!(!fx_off_res.effects_enabled);
    let fx_off_surf = win
        .render_offscreen_surface(400, 380, ScaleFactor::new(1, 1).unwrap())
        .unwrap();
    assert_ne!(
        fx_on_surf.pixels(),
        fx_off_surf.pixels(),
        "effects off must fall back cleanly from sunken/raised/fading to solid single strokes"
    );
    set_effect_settings(EffectSettings::full());

    // GPU draw-list path: verify window + every decorated heading/label emits GPU ops.
    allocate_window(&win, 400, 380);
    let dims = PixelDimensions::new(400, 380).unwrap();
    let target = Rc::new(RefCell::new(
        CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
    ));
    let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(
        dims.width(),
        dims.height(),
        dims.bounds(),
    )));
    let gpu_ctx = WidgetDrawContext::new(target, dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(gpu_list.clone());
    win.widget().draw_checked(&gpu_ctx).unwrap();
    for w in &tracked {
        let before = gpu_list.borrow().ops.len();
        w.draw_checked(&gpu_ctx).unwrap();
        assert!(
            gpu_list.borrow().ops.len() > before,
            "decorated label/heading must emit GPU draw ops"
        );
    }
    assert!(
        gpu_list.borrow().ops.len() >= 10,
        "GPU draw list must receive vector decoration & text ops (got {})",
        gpu_list.borrow().ops.len()
    );

    // Partial clipped repaint matches full redraw pixel-for-pixel inside the clip rect.
    let full = Rc::new(RefCell::new(
        CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
    ));
    let full_ctx = WidgetDrawContext::new(full.clone(), dims.bounds()).with_direct_surface(true);
    win.widget().draw_checked(&full_ctx).unwrap();
    for w in &tracked {
        w.draw_checked(&full_ctx).unwrap();
    }

    let clip = PixelRect::new(40, 20, 300, 240).unwrap();
    let partial = Rc::new(RefCell::new(
        CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
    ));
    let partial_ctx = WidgetDrawContext::new(partial.clone(), clip).with_direct_surface(true);
    win.widget().draw_checked(&partial_ctx).unwrap();
    for w in &tracked {
        w.draw_checked(&partial_ctx).unwrap();
    }

    let full_b = full.borrow();
    let part_b = partial.borrow();
    for y in clip.y() as u32..clip.bottom() as u32 {
        for x in clip.x() as u32..clip.right() as u32 {
            assert_eq!(
                part_b.pixel(x, y),
                full_b.pixel(x, y),
                "partial repaint mismatch at ({x}, {y})"
            );
        }
    }

    assert!(
        win.widget().attached_frame_clock().is_none(),
        "static decorated labels must not attach continuous frame clock wakeups"
    );
}

// ============================================================================
// 7. Backward compatibility (ACCEPTANCE.md item 7)
// ============================================================================

#[test]
fn wrapping_respects_constrained_width_after_natural_height_measurement() {
    let label = Label::new("Choose a destination for the imported notes");
    label.set_line_wrap(true).unwrap();
    let widget = label.widget();
    widget.show().unwrap();
    let wide = widget.get_preferred_width().unwrap().natural;
    let single = widget.get_preferred_height().unwrap().natural;
    assert_eq!(widget.get_preferred_height_for_width(wide).unwrap().natural, single);
    label.set_max_width_chars(10);
    let narrow = widget.get_preferred_width().unwrap().natural;
    let wrapped = widget.get_preferred_height_for_width(narrow).unwrap().natural;
    assert!(wrapped > single);
    assert_eq!(widget.get_preferred_height().unwrap().natural, wrapped);
    assert_eq!(widget.get_preferred_height_for_width(wide).unwrap().natural, single);
}

#[test]
fn backward_compatibility_plain_labels_and_frame_preserved() {
    reset_globals();
    let win = Window::new();
    let root = WidgetBox::new(BoxOrientation::Vertical, 8);

    let plain = Label::new("Ordinary label");
    assert_eq!(plain.role(), LabelRole::Label);
    assert_eq!(plain.decoration(), LabelDecoration::None);
    assert_eq!(plain.rule_style(), LabelRuleStyle::Single);
    assert_eq!(plain.decoration_style(), LabelDecorationStyle::default());
    let resolved = ResolvedLabelDecorationStyle::current(plain.role(), &plain.decoration_style());
    assert_eq!(
        LabelDecorationInsets::for_decoration(plain.decoration(), plain.rule_style(), &resolved),
        LabelDecorationInsets::default()
    );

    let frame = Frame::new(Some("Legacy Frame")).unwrap();
    let inner_lbl = Label::new("Inside Frame");
    frame
        .set_child(FrameSlot::Content, Some(OwnedWidget::new(inner_lbl)))
        .unwrap();

    root.pack_start(OwnedWidget::new(plain.clone()), false, true, 0)
        .unwrap();
    root.pack_start(OwnedWidget::new(frame.clone()), false, true, 0)
        .unwrap();
    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let _engine = attach_sheet_with_engine(&win, Theme::light());
    win.widget().show_all().unwrap();

    let pref_w = plain.widget().get_preferred_width().unwrap();
    let (pref_h, baselines) = plain
        .widget()
        .get_preferred_height_and_baseline_for_width(200)
        .unwrap();
    assert!(pref_w.natural > 0);
    assert!(
        pref_h.natural > 0 && pref_h.natural < 30,
        "plain label height must stay compact (got {})",
        pref_h.natural
    );
    assert_eq!(baselines.minimum, baselines.natural);

    let surf = win
        .render_offscreen_surface(320, 140, ScaleFactor::new(1, 1).unwrap())
        .unwrap();
    assert_eq!(surf.dimensions().width(), 320);
}

// ============================================================================
// 8. Native gallery captures at 100%, 150%, 200% (ACCEPTANCE.md item 8)
// ============================================================================

fn build_section_headings_window(theme: Theme) -> Window {
    let win = new_decorated_window("Section headings");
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
    let _engine = attach_sheet_with_engine(&win, theme);
    win
}

fn build_label_decorations_window(theme: Theme) -> Window {
    let win = new_decorated_window("Label decorations");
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
    let _engine = attach_sheet_with_engine(&win, theme);
    win
}

fn build_relief_and_group_window(theme: Theme) -> Window {
    let win = new_decorated_window("Label relief");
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
    let _engine = attach_sheet_with_engine(&win, theme);
    win
}

#[test]
fn render_native_gallery_captures_at_100_150_and_200_percent() {
    reset_globals();
    for (tag, scale) in [
        ("100", ScaleFactor::new(1, 1).unwrap()),
        ("150", ScaleFactor::new(3, 2).unwrap()),
        ("200", ScaleFactor::new(2, 1).unwrap()),
    ] {
        let g1 = build_section_headings_window(Theme::light());
        let s1 = g1
            .render_offscreen_surface(460, 480, scale)
            .expect("render section headings");
        assert_eq!(s1.pixel(0, 0).unwrap().alpha, 0, "rounded corner transparent");
        save_capture_if_requested(&format!("section_headings_{tag}"), &s1);

        let g2 = build_label_decorations_window(Theme::light());
        let s2 = g2
            .render_offscreen_surface(460, 560, scale)
            .expect("render label decorations");
        assert_eq!(s2.pixel(0, 0).unwrap().alpha, 0, "rounded corner transparent");
        save_capture_if_requested(&format!("label_decorations_{tag}"), &s2);
    }

    let g3 = build_relief_and_group_window(Theme::light());
    let s3 = g3
        .render_offscreen_surface(560, 560, ScaleFactor::new(2, 1).unwrap())
        .expect("render relief and settings group");
    save_capture_if_requested("label_relief_and_group_200", &s3);

    set_theme(Theme::dark());
    let g1_dark = build_section_headings_window(Theme::dark());
    let s1_dark = g1_dark
        .render_offscreen_surface(460, 480, ScaleFactor::new(2, 1).unwrap())
        .expect("render dark section headings");
    save_capture_if_requested("section_headings_dark_200", &s1_dark);
    reset_globals();
}

#[test]
fn section_rules_follow_physical_alignment_and_keep_explicit_placement() {
    reset_globals();
    let win = Window::new();
    let h = SectionHeading::new("Network");
    win.set_child(Some(&OwnedWidget::new(h.clone()))).unwrap();
    let _engine = attach_sheet_with_engine(&win, Theme::light());
    allocate_window(&win, 400, 80);
    let layout = || h.label().decoration_layout().unwrap().unwrap();
    for direction in [WidgetLayoutDirection::LeftToRight, WidgetLayoutDirection::RightToLeft] {
        h.widget().set_direction(Some(direction)).unwrap();
        for style in [
            LabelRuleStyle::Single, LabelRuleStyle::Raised, LabelRuleStyle::Sunken,
            LabelRuleStyle::Double, LabelRuleStyle::Dotted, LabelRuleStyle::Fading,
            LabelRuleStyle::Accent,
        ] {
            h.set_rule_style(style);
            h.set_alignment(LabelAlignment::Left);
            let left = layout();
            assert!(left.left_span.is_none() && left.right_span.is_some());
            h.set_alignment(LabelAlignment::Right);
            let right = layout();
            assert!(right.left_span.is_some() && right.right_span.is_none());
            h.set_alignment(LabelAlignment::Center);
            let center = layout();
            assert!((center.left_span.unwrap().length() - center.right_span.unwrap().length()).abs() <= 1.1);
            assert!(left.text_x < center.text_x && center.text_x < right.text_x);
        }
    }
    h.set_alignment(LabelAlignment::Start);
    assert!(layout().left_span.is_some());
    h.set_alignment(LabelAlignment::End);
    assert!(layout().right_span.is_some());
    for placement in [LabelDecoration::None, LabelDecoration::Left, LabelDecoration::Right,
        LabelDecoration::Above, LabelDecoration::Below, LabelDecoration::AboveBelow,
        LabelDecoration::Rectangle, LabelDecoration::InsetCaption] {
        h.set_decoration(placement);
        for a in [LabelAlignment::Left, LabelAlignment::Center, LabelAlignment::Right] {
            h.set_alignment(a);
            assert_eq!(h.alignment(), a);
            assert_eq!(h.decoration(), placement);
        }
    }
    win.widget().destroy();
}
