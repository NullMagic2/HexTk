//! Comprehensive acceptance tests and native visual captures for HexTk Classic ToggleButton.

#![deny(unsafe_code)]

use hex_toolkit::accessibility::AccessibleRole;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::frame::{Frame, FrameRelief};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::gpu::GpuDrawList;
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::header_bar::HeaderBarDecorationContext;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::image::{Image, ImageError, ImageIcon, ImageIconProvider, ImageIconRequest, ImagePixels};
use hex_toolkit::label_decoration::{LabelAlignment, LabelDecoration, LabelRuleStyle, SectionHeading};
use hex_toolkit::motion::{MotionSettings, set_motion_settings};
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::{STYLE_PROVIDER_PRIORITY_APPLICATION, StyleEnvironment};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::svg::SvgDocument;
use hex_toolkit::theme::{AccentColor, StyleEngine, Theme, ThemeVariant, set_theme};
use hex_toolkit::toggle_style::{TOGGLE_TOUCH_TARGET_PX, ToggleStyle};
use hex_toolkit::widget::{Button, Label, ToggleButton, WidgetDrawContext, WidgetStateFlags};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const GALLERY_CSS: &str = "
label.toggle-state-caption {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 14px;
    font-weight: 500;
    color: #475166;
    background-color: transparent;
}
button.demo-toggle label {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 14px;
    font-weight: 500;
}
frame.toggle-paper {
    background-color: #fafbfd;
}
label.toggle-sample {
    font-family: Ubuntu, Cantarell, 'Noto Sans', sans-serif;
    font-size: 17px;
    color: #263144;
    background-color: transparent;
}
";

const GALLERY_DARK_CSS: &str = "
label.toggle-state-caption { color: #aeb7c7; }
frame.toggle-paper { background-color: #242830; }
label.toggle-sample { color: #eceff4; }
";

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
    let _binding = engine.bind_screen(&env, &screen);
    let app = CssProvider::new();
    let mut css = String::from(GALLERY_CSS);
    if is_dark {
        css.push_str(GALLERY_DARK_CSS);
    }
    app.load_from_data(&css, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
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
    let Ok(dir) = std::env::var("HEXTK_CAPTURE_TOGGLE_DIR") else {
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

struct FormatIconProvider {
    color_hex: String,
}

impl ImageIconProvider for FormatIconProvider {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.load_for_scale(request, ScaleFactor::default())
    }

    fn load_for_scale(
        &self,
        request: &ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Name(name) = &request.icon else {
            return Ok(None);
        };
        let body = match name.as_ref() {
            "bold" => r#"<path d="M5.5 3.5h5.2a3.3 3.3 0 0 1 0 6.6H5.5zM5.5 10.1h6.0a3.4 3.4 0 0 1 0 6.8H5.5z" stroke-width="2.1"/>"#,
            "italic" => r#"<path d="M8.5 4h5M6.5 16h5M11 4L9 16" stroke-width="1.9"/>"#,
            "underline" => r#"<path d="M6 4v5.8a4 4 0 0 0 8 0V4M5.5 16.5h9" stroke-width="1.9"/>"#,
            _ => r#"<path d="M13.5 6.3c0-1.6-1.6-2.6-3.7-2.6-2.1 0-3.5 1.0-3.5 2.5 0 1.4 1.1 2.1 3.6 2.7 2.5.6 3.9 1.4 3.9 3.0 0 1.8-1.6 3.0-4.0 3.0-2.2 0-3.8-1.0-4.0-2.6M4 10h12" stroke-width="1.9"/>"#,
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" width="20" height="20" fill="none" stroke="{}" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#,
            self.color_hex
        );
        let doc = SvgDocument::parse(svg.as_bytes()).map_err(|_| {
            hex_toolkit::ToolkitError::new(
                hex_toolkit::ErrorDomain::Render,
                hex_toolkit::ErrorKind::InvalidArgument,
                "format icon svg",
            )
        })?;
        let logical = if request.width > 0 { request.width } else { 19 };
        let px = scale.snap_edge(i64::from(logical)).unwrap_or(i64::from(logical)).max(16) as u32;
        let pixels = doc.render(px, px, None).map_err(|_| {
            hex_toolkit::ToolkitError::new(
                hex_toolkit::ErrorDomain::Render,
                hex_toolkit::ErrorKind::Render,
                "format icon render",
            )
        })?;
        Ok(Some(Arc::new(pixels)))
    }
}

fn make_format_icon(kind: &str, active: bool, is_dark: bool) -> Image {
    let color = match (is_dark, active) {
        (false, false) => "#242b38",
        (false, true) => "#243a60",
        (true, false) => "#eceff4",
        (true, true) => "#f2f6ff",
    };
    let provider = Rc::new(FormatIconProvider {
        color_hex: color.to_owned(),
    });
    let img = Image::new_from_icon_name(Some(kind), IconSize::BUTTON, provider).unwrap();
    img.set_pixel_size(19).unwrap();
    img.widget().set_visible(true).unwrap();
    img
}

fn format_sample_markup(bold: bool, italic: bool, underline: bool, strike: bool) -> String {
    let mut s = String::from("HexTk Classic");
    if bold { s = format!("<b>{s}</b>"); }
    if italic { s = format!("<i>{s}</i>"); }
    if underline { s = format!("<u>{s}</u>"); }
    if strike { s = format!("<s>{s}</s>"); }
    s
}

struct GalleryBundle {
    window: Window,
    off_toggle: ToggleButton,
    on_toggle: ToggleButton,
    off_caption: Label,
    on_caption: Label,
    bold: ToggleButton,
    italic: ToggleButton,
    underline: ToggleButton,
    strike: ToggleButton,
    sample: Label,
    _engine: StyleEngine,
}

fn build_gallery(theme: Theme, narrow: bool) -> GalleryBundle {
    let is_dark = theme.variant == ThemeVariant::Dark;
    let win = new_decorated_window("Toggle buttons");
    let root = WidgetBox::new(BoxOrientation::Vertical, if narrow { 20 } else { 24 });
    let rw = root.widget();
    rw.set_margin_start(if narrow { 16 } else { 32 });
    rw.set_margin_end(if narrow { 16 } else { 32 });
    rw.set_margin_top(if narrow { 18 } else { 22 });
    rw.set_margin_bottom(if narrow { 20 } else { 26 });
    rw.set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();

    let states_grid = Grid::new();
    states_grid.set_column_homogeneous(true);
    states_grid.set_column_spacing(if narrow { 12 } else { 24 });
    states_grid.set_row_spacing(10);
    states_grid.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    states_grid.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);

    let off_caption = Label::new("Off");
    off_caption.set_alignment(LabelAlignment::Center);
    let _ = off_caption.widget().get_style_context().unwrap().add_class("toggle-state-caption");

    let on_caption = Label::new("On");
    on_caption.set_alignment(LabelAlignment::Center);
    let _ = on_caption.widget().get_style_context().unwrap().add_class("toggle-state-caption");

    let off_toggle = ToggleButton::new("Toggle button");
    off_toggle.widget().set_size_request(-1, 40);
    off_toggle.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    off_toggle.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    let _ = off_toggle.widget().get_style_context().unwrap().add_class("demo-toggle");

    let on_toggle = ToggleButton::new("Toggle button");
    on_toggle.set_active(true).unwrap();
    on_toggle.widget().set_size_request(-1, 40);
    on_toggle.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    on_toggle.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    let _ = on_toggle.widget().get_style_context().unwrap().add_class("demo-toggle");

    {
        let cap = off_caption.clone();
        let _ = off_toggle.connect_toggled(move |c| {
            let _ = cap.set_text(if c.current { "On" } else { "Off" });
        });
    }
    {
        let cap = on_caption.clone();
        let _ = on_toggle.connect_toggled(move |c| {
            let _ = cap.set_text(if c.current { "On" } else { "Off" });
        });
    }

    states_grid.attach_object(OwnedWidget::new(off_caption.clone()), GridAttachment::new(0, 0, 1, 1).unwrap()).unwrap();
    states_grid.attach_object(OwnedWidget::new(on_caption.clone()), GridAttachment::new(1, 0, 1, 1).unwrap()).unwrap();
    states_grid.attach_object(OwnedWidget::new(off_toggle.clone()), GridAttachment::new(0, 1, 1, 1).unwrap()).unwrap();
    states_grid.attach_object(OwnedWidget::new(on_toggle.clone()), GridAttachment::new(1, 1, 1, 1).unwrap()).unwrap();
    root.pack_start(OwnedWidget::new(states_grid), false, true, 0).unwrap();

    let fmt_sec = WidgetBox::new(BoxOrientation::Vertical, 14);
    fmt_sec.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    let heading = SectionHeading::new("Text formatting");
    heading.set_decoration(LabelDecoration::Trailing);
    heading.set_rule_style(LabelRuleStyle::Single);
    heading.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    heading.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    fmt_sec.pack_start(heading.into_owned_widget(), false, true, 0).unwrap();

    let tools = WidgetBox::new(BoxOrientation::Horizontal, if narrow { 10 } else { 8 });
    tools.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);

    let make_tool = |kind: &'static str, name: &str, active: bool| -> ToggleButton {
        let btn = ToggleButton::new_empty();
        if active { btn.set_active(true).unwrap(); }
        let img = make_format_icon(kind, active, is_dark);
        btn.button().set_image(Some(&img)).unwrap();
        btn.widget().set_size_request(if narrow { 45 } else { 42 }, 38);
        if let Ok(acc) = btn.widget().get_accessible() {
            acc.set_name(Some(name));
        }
        let b_clone = btn.clone();
        let _ = btn.connect_toggled(move |c| {
            let next = make_format_icon(kind, c.current, is_dark);
            let _ = b_clone.button().set_image(Some(&next));
        });
        btn
    };

    let bold = make_tool("bold", "Bold", true);
    let italic = make_tool("italic", "Italic", false);
    let underline = make_tool("underline", "Underline", false);
    let strike = make_tool("strike", "Strikethrough", false);
    for t in [&bold, &italic, &underline, &strike] {
        tools.pack_start(OwnedWidget::new(t.clone()), false, false, 0).unwrap();
    }
    fmt_sec.pack_start(OwnedWidget::new(tools), false, false, 0).unwrap();

    let paper = Frame::new(None).unwrap();
    paper.set_relief(FrameRelief::Outline).unwrap();
    paper.set_padding(12, 10).unwrap();
    paper.widget().set_size_request(-1, 48);
    paper.widget().set_expand(WidgetLayoutAxis::Horizontal, true).unwrap();
    paper.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
    let _ = paper.widget().get_style_context().unwrap().add_class("toggle-paper");

    let sample = Label::new("");
    sample.set_alignment(LabelAlignment::Center);
    sample.set_markup(format_sample_markup(true, false, false, false)).unwrap();
    let _ = sample.widget().get_style_context().unwrap().add_class("toggle-sample");
    paper.set_content(Some(OwnedWidget::new(sample.clone()))).unwrap();
    fmt_sec.pack_start(OwnedWidget::new(paper), false, true, 0).unwrap();
    root.pack_start(OwnedWidget::new(fmt_sec), false, true, 0).unwrap();

    let update_sample = {
        let (b, i, u, s, lbl) = (bold.clone(), italic.clone(), underline.clone(), strike.clone(), sample.clone());
        Rc::new(move || {
            let _ = lbl.set_markup(format_sample_markup(b.is_active(), i.is_active(), u.is_active(), s.is_active()));
        })
    };
    for t in [&bold, &italic, &underline, &strike] {
        let cb = update_sample.clone();
        let _ = t.connect_toggled(move |_| cb());
    }

    win.set_child(Some(&OwnedWidget::new(root))).unwrap();
    let _engine = attach_theme(&win, theme);
    GalleryBundle {
        window: win, off_toggle, on_toggle, off_caption, on_caption,
        bold, italic, underline, strike, sample, _engine,
    }
}

// ============================================================================
// 1. Centered layout invariance (no indicator glyph or horizontal shift)
// ============================================================================

#[test]
fn toggle_button_has_no_indicator_space_and_preserves_exact_bounds() {
    reset_globals();
    let win = new_decorated_window("Toggle bounds");
    let tb = ToggleButton::new("Toggle button");
    tb.widget().set_size_request(200, 40);
    win.set_child(Some(&OwnedWidget::new(tb.clone()))).unwrap();
    let _eng = attach_theme(&win, Theme::light());

    allocate_window(&win, 300, 120);
    let alloc_off = tb.widget().allocation();
    let child_off = tb.button().get_child().unwrap().widget_state().allocation();
    let pref_w_off = tb.widget().get_preferred_width().unwrap();
    let pref_h_off = tb.widget().get_preferred_height().unwrap();

    tb.set_active(true).unwrap();
    allocate_window(&win, 300, 120);
    let alloc_on = tb.widget().allocation();
    let child_on = tb.button().get_child().unwrap().widget_state().allocation();
    let pref_w_on = tb.widget().get_preferred_width().unwrap();
    let pref_h_on = tb.widget().get_preferred_height().unwrap();

    assert_eq!(alloc_off, alloc_on, "button bounds must not change on toggle");
    assert_eq!(child_off, child_on, "child layout allocation must stay centered and identical");
    assert_eq!(pref_w_off, pref_w_on);
    assert_eq!(pref_h_off, pref_h_on);
    assert_eq!(tb.widget().style_class().get_css_name(), "button");
}

// ============================================================================
// 2. Persistent state, press/release/cancel, signals, a11y, disabled, inconsistent
// ============================================================================

#[test]
fn toggle_button_signals_interaction_accessibility_disabled_and_inconsistent() {
    reset_globals();
    let g = build_gallery(Theme::light(), false);
    g.window.widget().show_all().unwrap();

    // Independent Off/On captions & single toggled signal per real change.
    let count = Rc::new(Cell::new(0usize));
    let c2 = count.clone();
    g.off_toggle.connect_toggled(move |_| c2.set(c2.get() + 1)).unwrap();

    assert!(!g.off_toggle.is_active());
    assert_eq!(g.off_caption.text(), "Off");
    assert!(g.on_toggle.is_active());
    assert_eq!(g.on_caption.text(), "On");

    // Repeated identical set_active emits zero signals.
    g.off_toggle.set_active(false).unwrap();
    assert_eq!(count.get(), 0);

    // Real change emits exactly one signal and persists through focus/pointer changes.
    g.off_toggle.set_active(true).unwrap();
    assert_eq!(count.get(), 1);
    assert!(g.off_toggle.is_active());
    assert!(g.off_toggle.widget().get_state_flags().contains(WidgetStateFlags::CHECKED));
    assert_eq!(g.off_caption.text(), "On");

    // Completing transition animation NEVER emits a second toggled signal.
    g.off_toggle.step_transitions(200.0);
    assert_eq!(count.get(), 1);
    assert!(!g.off_toggle.is_animating());

    // Canceling press (pressed -> leave -> release outside) leaves state intact.
    g.off_toggle.button().enter().unwrap();
    g.off_toggle.button().pressed().unwrap();
    g.off_toggle.button().leave().unwrap();
    g.off_toggle.button().released().unwrap();
    assert!(g.off_toggle.is_active(), "cancelled press must preserve toggle state");
    assert_eq!(count.get(), 1);

    // Formatting toolbar combines Bold, Italic, Underline, Strikethrough live.
    assert!(g.bold.is_active());
    g.italic.activate().unwrap();
    g.underline.activate().unwrap();
    g.strike.activate().unwrap();
    assert!(g.bold.is_active() && g.italic.is_active() && g.underline.is_active() && g.strike.is_active());
    assert_eq!(g.sample.text(), "HexTk Classic");
    assert_eq!(g.sample.label(), "<s><u><i><b>HexTk Classic</b></i></u></s>");

    // Accessibility role, name, pressed/unpressed/mixed states, and mnemonics.
    let mnem = ToggleButton::new_with_mnemonic("_Bold");
    assert_eq!(mnem.widget().get_accessible().unwrap().get_role(), AccessibleRole::TOGGLE_BUTTON);
    assert_eq!(mnem.widget().get_accessible().unwrap().get_value().as_deref(), Some("unpressed"));
    mnem.set_active(true).unwrap();
    assert_eq!(mnem.widget().get_accessible().unwrap().get_value().as_deref(), Some("pressed"));
    mnem.set_inconsistent(true).unwrap();
    assert!(mnem.get_inconsistent());
    assert!(mnem.widget().get_state_flags().contains(WidgetStateFlags::INCONSISTENT));
    assert_eq!(mnem.widget().get_accessible().unwrap().get_value().as_deref(), Some("mixed"));

    // Disabled retains state and suppresses activation.
    let dis = ToggleButton::new("Disabled");
    dis.set_active(true).unwrap();
    dis.widget().set_sensitive(false).unwrap();
    assert!(dis.activate().is_err());
    assert!(dis.is_active());

    // Ordinary Button is NOT hijacked by ToggleButton chrome.
    let plain_btn = Button::new("Ordinary");
    assert_eq!(plain_btn.widget().style_class().get_type_name(), "GtkButton");
}

// ============================================================================
// 3. Animations, rapid reversal, reduced motion, effects off, fallback CSS, GPU
// ============================================================================

#[test]
fn toggle_button_animations_effects_fallback_css_and_gpu_parity() {
    reset_globals();

    // 3a. Interruptible 145 ms transition + rapid reversal + reduced motion + zero idle frames.
    let win = new_decorated_window("Toggle anim");
    let tb = ToggleButton::new("Toggle");
    tb.widget().set_size_request(180, 40);
    win.set_child(Some(&OwnedWidget::new(tb.clone()))).unwrap();
    let _eng = attach_theme(&win, Theme::light());
    allocate_window(&win, 260, 120);

    set_motion_settings(MotionSettings::full());
    tb.set_active(true).unwrap();
    assert!(tb.is_animating());
    assert!(tb.step_transitions(70.0));
    let mid = tb.visual_checked_progress();
    assert!(mid > 0.1 && mid < 0.95, "mid-transition progress expected (got {mid})");
    // Reverse rapidly mid-flight from current displayed value!
    tb.set_active(false).unwrap();
    assert!(tb.is_animating());
    assert!(!tb.step_transitions(200.0));
    assert!(!tb.is_animating());
    assert!(tb.visual_checked_progress() <= 0.01);
    assert!(win.widget().attached_frame_clock().is_none());

    // Reduced motion snaps immediately.
    set_motion_settings(MotionSettings::reduced());
    tb.set_active(true).unwrap();
    assert!(!tb.is_animating());
    assert!((tb.visual_checked_progress() - 1.0).abs() < 1e-4);

    // Touch target >= 44 x 44 px + RTL layout + long translated label.
    tb.set_touch_target(true);
    assert!(tb.widget().get_preferred_width().unwrap().minimum >= TOGGLE_TOUCH_TARGET_PX as i32);
    assert!(tb.widget().get_preferred_height().unwrap().minimum >= TOGGLE_TOUCH_TARGET_PX as i32);
    tb.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    tb.set_label("Configurações avançadas de formatação").unwrap();

    // 3b. Visual distinction across Off, On, Hover, Focus, Disabled Off, Disabled On, Effects Off,
    // Classic Dark, Custom Accent, and Fallback stylesheet (without explicit StyleEngine!).
    let render_one = |checked: bool, hover: bool, focused: bool, disabled: bool, with_engine: bool, theme: Theme, fx: EffectSettings| -> Vec<RgbaPixel> {
        set_theme(theme.clone());
        set_effect_settings(fx);
        set_motion_settings(MotionSettings::reduced());
        let w = new_decorated_window("State");
        let b = ToggleButton::new("Toggle button");
        b.widget().set_size_request(180, 40);
        b.widget().set_margin_start(16);
        b.widget().set_margin_top(16);
        if checked { b.set_active(true).unwrap(); }
        if disabled { b.widget().set_sensitive(false).unwrap(); }
        w.set_child(Some(&OwnedWidget::new(b.clone()))).unwrap();
        let _eng = if with_engine { Some(attach_theme(&w, theme)) } else { None };
        if hover { let _ = b.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false); }
        if focused { let _ = b.widget().set_state_flags(WidgetStateFlags::FOCUSED, false); }
        w.render_offscreen_surface(240, 120, ScaleFactor::new(1, 1).unwrap())
            .unwrap()
            .pixels()
            .to_vec()
    };

    let off = render_one(false, false, false, false, true, Theme::light(), EffectSettings::full());
    let on = render_one(true, false, false, false, true, Theme::light(), EffectSettings::full());
    let hover = render_one(false, true, false, false, true, Theme::light(), EffectSettings::full());
    let focused = render_one(true, false, true, false, true, Theme::light(), EffectSettings::full());
    let dis_off = render_one(false, false, false, true, true, Theme::light(), EffectSettings::full());
    let dis_on = render_one(true, false, false, true, true, Theme::light(), EffectSettings::full());
    let fx_off_a = render_one(false, false, false, false, true, Theme::light(), EffectSettings::off());
    let fx_off_b = render_one(true, false, false, false, true, Theme::light(), EffectSettings::off());
    let fb_off = render_one(false, false, false, false, false, Theme::light(), EffectSettings::full());
    let fb_on = render_one(true, false, false, false, false, Theme::light(), EffectSettings::full());
    let dark_on = render_one(true, false, false, false, true, Theme::dark(), EffectSettings::full());
    let custom_accent = render_one(
        true, false, false, false, true,
        Theme::light().with_accent(AccentColor::from_rgb(0xC9, 0x4E, 0x3A)),
        EffectSettings::full(),
    );

    assert_ne!(off, on, "Off and On faces must be visibly distinct");
    assert_ne!(off, hover, "Hover halo/brightness must be visible");
    assert_ne!(on, focused, "Keyboard focus ring must be visible on On state");
    assert_ne!(dis_off, dis_on, "Disabled Off and Disabled On must stay distinguishable");
    assert_ne!(on, dis_on, "Disabled On must differ from enabled On");
    assert_ne!(fx_off_a, fx_off_b, "Effects off must remain legible between Off and On");
    assert_ne!(fb_off, fb_on, "Fallback stylesheet without StyleEngine must distinguish Off and On");
    assert_ne!(on, dark_on, "Classic Dark must differ from Classic Light");
    assert_ne!(on, custom_accent, "Custom accent override must tint ToggleButton On face");

    // Verify exact Classic Light sRGB accent mixes in ToggleStyle.
    let style = ToggleStyle::resolve(&Theme::light(), &EffectSettings::full());
    assert_eq!(style.on_border, RgbaPixel::new(0x41, 0x65, 0x9F, 255));
    assert_eq!(style.off_border, Theme::light().palette.borders.default.pixel());
    assert_eq!(style.off_ink, Theme::light().palette.text.primary.pixel());

    // GPU draw-list path emits ops for ToggleButton.
    reset_globals();
    let g = build_gallery(Theme::light(), false);
    allocate_window(&g.window, 560, 340);
    let dims = PixelDimensions::new(560, 340).unwrap();
    let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(dims.width(), dims.height(), dims.bounds())));
    let gpu_ctx = WidgetDrawContext::new(target, dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(gpu_list.clone());
    g.off_toggle.widget().draw_checked(&gpu_ctx).unwrap();
    let after_off = gpu_list.borrow().ops.len();
    assert!(after_off > 0);
    g.on_toggle.widget().draw_checked(&gpu_ctx).unwrap();
    assert!(gpu_list.borrow().ops.len() > after_off);
}

// ============================================================================
// 4. Multi-scale native captures (100%, 125%, 150%, 175%, 200%, narrow, dark)
// ============================================================================

#[test]
fn render_toggle_button_gallery_captures_all_scales() {
    reset_globals();
    let g = build_gallery(Theme::light(), false);
    for (tag, scale) in [
        ("100", ScaleFactor::new(1, 1).unwrap()),
        ("125", ScaleFactor::new(5, 4).unwrap()),
        ("150", ScaleFactor::new(3, 2).unwrap()),
        ("175", ScaleFactor::new(7, 4).unwrap()),
        ("200", ScaleFactor::new(2, 1).unwrap()),
    ] {
        let s = g
            .window
            .render_offscreen_surface(560, 340, scale)
            .expect("render toggle gallery");
        assert_eq!(s.pixel(0, 0).unwrap().alpha, 0);
        save_capture_if_requested(&format!("hextk_toggle_buttons_{tag}"), &s);
    }

    let gn = build_gallery(Theme::light(), true);
    let sn = gn
        .window
        .render_offscreen_surface(320, 340, ScaleFactor::new(2, 1).unwrap())
        .expect("render narrow toggle gallery");
    save_capture_if_requested("hextk_toggle_buttons_narrow_200", &sn);

    set_theme(Theme::dark());
    let gd = build_gallery(Theme::dark(), false);
    let sd = gd
        .window
        .render_offscreen_surface(560, 340, ScaleFactor::new(2, 1).unwrap())
        .expect("render dark toggle gallery");
    save_capture_if_requested("hextk_toggle_buttons_dark_200", &sd);
    reset_globals();
}

#[test]
fn toggle_uses_window_clock_and_stops_when_settled() {
    reset_globals();
    let win = new_decorated_window("Notes");
    let toolbar = WidgetBox::new(BoxOrientation::Horizontal, 10);
    let pin = ToggleButton::new("Pinned");
    toolbar.pack_start(OwnedWidget::new(pin.clone()), true, true, 0).unwrap();
    win.set_child(Some(&OwnedWidget::new(toolbar))).unwrap();
    allocate_window(&win, 240, 120);
    let clock = hex_toolkit::GdkFrameClock::new();
    win.widget().attach_frame_clock(&clock, None).unwrap();
    assert!(pin.widget().attached_frame_clock().is_none());
    assert!(pin.widget().bound_frame_clock().unwrap().is_some());

    pin.set_active(true).unwrap();
    clock.drive_at(1_000).unwrap();
    let first = pin.visual_checked_progress();
    assert!(first > 0.0 && first < 0.5, "first inherited tick got {first}");
    // Hover and press changes must not schedule additional ticks on the same frame.
    pin.button().enter().unwrap();
    pin.button().pressed().unwrap();
    clock.drive_at(21_000).unwrap();
    let second = pin.visual_checked_progress();
    assert!(second > first && second < 0.55, "expected one step, got {second}");
    pin.button().leave().unwrap();
    pin.button().released().unwrap();
    for i in 2..=10 { clock.drive_at(1_000 + i * 20_000).unwrap(); }
    assert_eq!(pin.visual_checked_progress(), 1.0);
    pin.set_active(false).unwrap();
    for i in 11..=21 { clock.drive_at(1_000 + i * 20_000).unwrap(); }
    assert_eq!(pin.visual_checked_progress(), 0.0);
    assert!(!pin.is_animating());
    assert!(!clock.drive_at(600_000).unwrap(), "idle toggle kept ticking");
}

#[test]
fn toggle_repaints_the_face_after_clockless_state_changes() {
    reset_globals();
    let win = new_decorated_window("Notes");
    let pin = ToggleButton::new("Pinned");
    win.set_child(Some(&OwnedWidget::new(pin.clone()))).unwrap();
    let capture = || {
        let surface = win.render_offscreen_surface(240, 120, ScaleFactor::default()).unwrap();
        let a = pin.widget().allocation();
        // Sample the face well away from the label, border and corners.
        surface.pixel((a.x + 16) as u32, (a.y + 6) as u32).unwrap()
    };
    let off = capture();
    pin.set_active(true).unwrap();
    assert_ne!(capture(), off, "only the text changed when toggled on");
    pin.set_active(false).unwrap();
    assert_eq!(capture(), off, "raised face was not restored");
    assert!(!pin.is_animating());
}

#[test]
fn resting_controls_render_the_base_button_face() {
    use hex_toolkit::combo_box::ComboBoxText;
    use hex_toolkit::menu::{Menu, MenuEnvironment};
    use hex_toolkit::{ColorButton, MenuButton, ThemeColor};

    reset_globals();
    let mut custom = Theme::light();
    custom.palette.surfaces.elevated = ThemeColor::from_hex(0xe5daf7);
    for (theme, expected) in [
        (Theme::light(), 0xe4e4e9),
        (Theme::dark(), 0x2a314c),
        (custom, 0xe5daf7),
    ] {
        set_theme(theme.clone());
        let win = new_decorated_window("Buttons");
        let column = WidgetBox::new(BoxOrientation::Vertical, 4);
        let options = MenuButton::new();
        options.set_caption("Options").unwrap();
        let menu = Menu::new(&MenuEnvironment::default()).unwrap();
        options.set_popup(Some(&menu)).unwrap();
        let combo = ComboBoxText::new().unwrap();
        combo.append_text("English").unwrap();
        combo.set_active(Some(0)).unwrap();
        let controls = [
            ("button", OwnedWidget::new(Button::new("Apply"))),
            ("toggle", OwnedWidget::new(ToggleButton::new("Pinned"))),
            ("menu", OwnedWidget::new(options)),
            ("combo", OwnedWidget::new(combo)),
            ("color", OwnedWidget::new(ColorButton::new().unwrap())),
        ];
        for (_, item) in &controls {
            item.widget_state().set_size_request(180, 40);
            column.pack_start(item.clone(), false, true, 0).unwrap();
        }
        win.set_child(Some(&OwnedWidget::new(column))).unwrap();
        let _engine = attach_theme(&win, theme.clone());
        win.widget().show_all().unwrap();
        let image = win.render_offscreen_surface(240, 320, ScaleFactor::default()).unwrap();
        for (name, item) in &controls {
            let a = item.widget_state().allocation();
            assert!(a.width >= 180 && a.height >= 40);
            if *name == "color" {
                // The ColorButton subclass supplies a centered dial instead of a rectangular face.
                let center = image.pixel((a.x + a.width / 2) as u32, (a.y + a.height / 2) as u32).unwrap();
                assert_eq!(center, ThemeColor::BLACK.pixel());
                let outside = image.pixel((a.x + 16) as u32, (a.y + 5) as u32).unwrap();
                assert_ne!(outside, ThemeColor::from_hex(expected).pixel());
                continue;
            }
            for y in [5, a.height - 6] {
                let pixel = image.pixel((a.x + 16) as u32, (a.y + y) as u32).unwrap();
                assert_eq!(pixel, ThemeColor::from_hex(expected).pixel(), "{name} at {y} in {:?}", theme.variant);
            }
        }
    }
    reset_globals();
}
