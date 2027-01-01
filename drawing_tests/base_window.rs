//! Integration tests and native visual captures for the unified HexTk Base Window Chrome
//! (Gemini Neon Classic Light default decoration, Ocaso/Dark theme isolation, window-inheriting
//! widget reuse, custom titlebar preservation, fractional scaling, reduced motion, CPU & GPU).

#![deny(unsafe_code)]

use hex_toolkit::about_dialog::AboutDialog;
use hex_toolkit::accelerator::AcceleratorPolicy;
use hex_toolkit::application::{Application, ApplicationRuntime, ApplicationWindow};
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::dialog::{DialogWindow, MessageButtons, MessageDialog, MessageType};
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::file_chooser::{FileChooserAction, FileChooserDialog};
use hex_toolkit::file_filter::FilterMimeDatabase;
use hex_toolkit::font_chooser::FontChooserDialog;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::gpu::GpuDrawList;
use hex_toolkit::header_bar::{HeaderBar, HeaderBarDecorationContext};
use hex_toolkit::motion::set_reduced_motion;
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::theme::{StyleEngine, Theme, ThemeColor, set_theme};
use hex_toolkit::widget::{WidgetDrawContext, WidgetStateFlags};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowControlRequest};
use hex_toolkit::window_chrome::{
    CLASSIC_BUTTON_DIAMETER_PX, CLASSIC_BUTTON_GAP_PX, CLASSIC_BUTTON_TRAILING_INSET_PX,
    CLASSIC_COMPACT_BREAKPOINT_PX, CLASSIC_COMPACT_LEADING_INSET_PX, CLASSIC_CONTROL_ICON_PX,
    CLASSIC_CORNER_RADIUS_PX, CLASSIC_HOVER_TRANSITION_MS, CLASSIC_PRESSED_BRIGHTNESS,
    CLASSIC_TITLE_COMPACT_FONT_PX, CLASSIC_TITLE_FONT_PX, CLASSIC_TITLE_RESERVE_PX,
    CLASSIC_TITLEBAR_HEIGHT_PX, WindowChromeAnimator, WindowChromeLayout, WindowChromeMetrics,
    WindowChromeStyle, WindowControlKind, classic_light_decoration_css, corner_insets,
    render_control_icon_pixels, window_control_svg,
};
use hex_toolkit::{
    Assistant, AssistantOptions, ColorChooserDialog, FontMap, MainContext, ShortcutsWindow,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

fn reset_globals() {
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
    set_reduced_motion(false);
}

fn bind_subtree_screen(obj: &OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) {
    if let Ok(ctx) = obj.widget_state().get_style_context() {
        ctx.set_screen(Some(screen), Some(env));
    }
    if let Ok(children) = obj.all_children() {
        for child in children {
            bind_subtree_screen(&child, screen, env);
        }
    }
}

fn attach_classic_sheet(win: &Window) {
    // Bind a headless GdkScreen + StyleEnvironment + Theme::light() StyleEngine so the exact
    // real-display CONTROL_DEFAULTS + Theme::to_css() pipeline styles every widget in the tree.
    let display = GdkDisplay::new(":99").expect("headless display");
    let screen = GdkScreen::new(&display, 0, ":99.0").expect("headless screen");
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(Theme::light());
    let _binding = engine.bind_screen(&env, &screen);
    bind_subtree_screen(&OwnedWidget::new(win.clone()), &screen, &env);
}

fn render_window_surface(
    win: &Window,
    width: u32,
    height: u32,
    scale: ScaleFactor,
) -> CpuSurface {
    win.render_offscreen_surface(width, height, scale)
        .expect("render_offscreen_surface")
}

fn save_capture_if_requested(name: &str, surface: &CpuSurface) {
    let Ok(dir) = std::env::var("HEXTK_CAPTURE_CHROME_DIR") else {
        return;
    };
    let path = PathBuf::from(dir).join(format!("{name}.png"));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let png = encode_png_rgba(
        surface.dimensions(),
        surface.pixels(),
        hex_toolkit::color::RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .expect("encode png");
    std::fs::write(&path, png.bytes()).expect("write png");
}

#[test]
fn visual_contract_metrics_and_canonical_svgs_match_specification() {
    reset_globals();
    let m = WindowChromeMetrics::classic();
    assert_eq!(m.corner_radius, 20.0);
    assert_eq!(CLASSIC_CORNER_RADIUS_PX, 20.0);
    assert_eq!(m.titlebar_height, 47);
    assert_eq!(CLASSIC_TITLEBAR_HEIGHT_PX, 47);
    assert_eq!(m.button_diameter, 27);
    assert_eq!(CLASSIC_BUTTON_DIAMETER_PX, 27);
    assert_eq!(m.button_gap, 6);
    assert_eq!(CLASSIC_BUTTON_GAP_PX, 6);
    assert_eq!(m.button_trailing_inset, 10);
    assert_eq!(CLASSIC_BUTTON_TRAILING_INSET_PX, 10);
    assert_eq!(m.icon_size, 18);
    assert_eq!(CLASSIC_CONTROL_ICON_PX, 18);
    assert_eq!(m.title_reserve, 111);
    assert_eq!(CLASSIC_TITLE_RESERVE_PX, 111);
    assert_eq!(m.compact_breakpoint, 350);
    assert_eq!(CLASSIC_COMPACT_BREAKPOINT_PX, 350);
    assert_eq!(m.compact_leading_inset, 14);
    assert_eq!(CLASSIC_COMPACT_LEADING_INSET_PX, 14);
    assert_eq!(m.title_font_px, 16.0);
    assert_eq!(CLASSIC_TITLE_FONT_PX, 16.0);
    assert_eq!(m.title_compact_font_px, 15.0);
    assert_eq!(CLASSIC_TITLE_COMPACT_FONT_PX, 15.0);
    assert_eq!(m.hover_transition_ms, 140);
    assert_eq!(CLASSIC_HOVER_TRANSITION_MS, 140);
    assert!((m.pressed_brightness - 0.91).abs() < 1e-6);
    assert!((CLASSIC_PRESSED_BRIGHTNESS - 0.91).abs() < 1e-6);
    CssStylesheet::parse(&classic_light_decoration_css(), 650)
        .expect("classic_light_decoration_css must parse cleanly");

    // Verify all 4 canonical SVGs render cleanly at 100%, 150%, and 200% with opaque glyphs.
    let style = WindowChromeStyle::classic_light();
    assert!(window_control_svg(WindowControlKind::Minimize).contains("11.5"));
    assert!(window_control_svg(WindowControlKind::Close).contains("stroke-width=\"1.95\""));
    assert!(window_control_svg(WindowControlKind::Maximize).contains("stroke-width=\"1.65\""));
    assert!(window_control_svg(WindowControlKind::Restore).contains("stroke-width=\"1.65\""));

    for scale in [
        ScaleFactor::new(1, 1).unwrap(),
        ScaleFactor::new(3, 2).unwrap(),
        ScaleFactor::new(2, 1).unwrap(),
    ] {
        for kind in [
            WindowControlKind::Minimize,
            WindowControlKind::Maximize,
            WindowControlKind::Restore,
            WindowControlKind::Close,
        ] {
            let icon = render_control_icon_pixels(
                kind,
                CLASSIC_CONTROL_ICON_PX,
                scale,
                style.button_glyph_rest,
            )
            .expect("render canonical control svg");
            let expected = scale.snap_edge(i64::from(CLASSIC_CONTROL_ICON_PX)).unwrap() as u32;
            assert_eq!(icon.dimensions().width(), expected);
            assert_eq!(icon.dimensions().height(), expected);
            assert!(
                icon.surface().pixels().iter().any(|p| p.alpha > 200),
                "{kind:?} at {scale:?} must have visible opaque stroke pixels"
            );
        }
    }
}

#[test]
fn layout_hit_testing_gaps_compact_mode_rtl_and_corner_insets() {
    let m = WindowChromeMetrics::classic();
    let controls = [
        WindowControlKind::Minimize,
        WindowControlKind::Maximize,
        WindowControlKind::Close,
    ];
    let scale_1x = ScaleFactor::new(1, 1).unwrap();
    let layout = WindowChromeLayout::compute(m, 520, 260, scale_1x, &controls, false, false, false);

    assert!(!layout.compact);
    assert!(layout.title_centered);
    assert_eq!(layout.corner_radii, [20.0; 4]);
    assert_eq!(layout.titlebar_rect.height, 47);
    assert_eq!(layout.title_rect.x, 111);
    assert_eq!(layout.title_rect.width, 520 - 222);

    // Trailing Close button is 10 px from right edge, 27 px wide, 6 px gaps between controls.
    let min_r = layout.buttons[0].logical_rect;
    let max_r = layout.buttons[1].logical_rect;
    let close_r = layout.buttons[2].logical_rect;
    assert_eq!(close_r.x, 520 - 10 - 27);
    assert_eq!(close_r.width, 27);
    assert_eq!(close_r.height, 27);
    assert_eq!(close_r.x - (max_r.x + max_r.width), 6);
    assert_eq!(max_r.x - (min_r.x + min_r.width), 6);

    // Clicking centers hits the right buttons.
    let cy = f64::from(close_r.y) + 13.5;
    assert_eq!(
        layout.hit_test_logical(f64::from(min_r.x) + 13.5, cy),
        Some(WindowControlKind::Minimize)
    );
    assert_eq!(
        layout.hit_test_logical(f64::from(max_r.x) + 13.5, cy),
        Some(WindowControlKind::Maximize)
    );
    assert_eq!(
        layout.hit_test_logical(f64::from(close_r.x) + 13.5, cy),
        Some(WindowControlKind::Close)
    );

    // Clicking in the 6 px gaps or trailing 10 px margin MUST hit None (never adjacent buttons).
    let gap_min_max = f64::from(min_r.x + min_r.width) + 3.0;
    let gap_max_close = f64::from(max_r.x + max_r.width) + 3.0;
    let trailing_margin = 520.0 - 4.0;
    assert_eq!(layout.hit_test_logical(gap_min_max, cy), None);
    assert_eq!(layout.hit_test_logical(gap_max_close, cy), None);
    assert_eq!(layout.hit_test_logical(trailing_margin, cy), None);

    // Maximized and fullscreen clear corner radii to 0.
    let max_layout = WindowChromeLayout::compute(m, 520, 260, scale_1x, &controls, false, true, false);
    assert_eq!(max_layout.corner_radii, [0.0; 4]);
    let full_layout = WindowChromeLayout::compute(m, 520, 260, scale_1x, &controls, false, false, true);
    assert_eq!(full_layout.corner_radii, [0.0; 4]);
    assert_eq!(full_layout.titlebar_rect.height, 0);

    // Narrow compact mode (<= 350 px): 15 px title, 14 px leading inset, leading-aligned.
    let compact = WindowChromeLayout::compute(m, 340, 200, scale_1x, &controls, false, false, false);
    assert!(compact.compact);
    assert!(!compact.title_centered);
    assert_eq!(compact.title_font_px, 15.0);
    assert_eq!(compact.title_rect.x, 14);
    assert!(compact.title_rect.x + compact.title_rect.width <= compact.buttons[0].logical_rect.x);

    // RTL mirroring flips trailing edge to the left (Close at x = 10 px).
    let rtl = WindowChromeLayout::compute(m, 520, 260, scale_1x, &controls, true, false, false);
    assert_eq!(rtl.buttons[2].logical_rect.x, 10);
    assert_eq!(rtl.buttons[1].logical_rect.x, 10 + 27 + 6);
    assert_eq!(rtl.buttons[0].logical_rect.x, 10 + 2 * (27 + 6));
    assert_eq!(
        rtl.hit_test_logical(10.0 + 13.5, cy),
        Some(WindowControlKind::Close)
    );

    // Corner insets at 200% scale have 40 rows (20 px * 2) and monotonically decrease to 0.
    let insets_2x = corner_insets(ScaleFactor::new(2, 1).unwrap(), CLASSIC_CORNER_RADIUS_PX);
    assert_eq!(insets_2x.len(), 40);
    assert!(insets_2x[0] > 0 && insets_2x[39] == 0);
    assert!(insets_2x.windows(2).all(|w| w[0] >= w[1]));
}

#[test]
fn all_window_inheriting_widgets_reuse_base_window_chrome() {
    reset_globals();

    // 1. Plain Window with default base decoration.
    let base = Window::new();
    base.set_title(Some("Base Window")).unwrap();
    base.install_default_csd_titlebar().unwrap();
    assert_eq!(base.corner_radii(520, 260), [20.0; 4]);
    assert!(
        base.widget()
            .get_style_context()
            .unwrap()
            .has_class("default-decoration")
    );

    // 2. ApplicationWindow inherits Window directly.
    let app_rt = ApplicationRuntime::default();
    let app = Application::new(Some("org.hextk.BaseChromeTest"), &app_rt).expect("create app");
    app.register().expect("register app");
    let app_win = ApplicationWindow::new(&app).expect("create ApplicationWindow");
    assert!(app_win.header_bar().is_some());
    assert_eq!(app_win.window().corner_radii(640, 400), [20.0; 4]);
    assert!(
        app_win
            .window()
            .widget()
            .get_style_context()
            .unwrap()
            .has_class("default-decoration")
    );

    // 3. DialogWindow (with header bar) reuses Window::install_base_header_bar.
    let dlg_hb = DialogWindow::new(Some("Settings"), true).expect("DialogWindow(hb)");
    assert_eq!(dlg_hb.window().corner_radii(480, 320), [20.0; 4]);
    assert!(
        dlg_hb
            .window()
            .widget()
            .get_style_context()
            .unwrap()
            .has_class("default-decoration")
    );
    let dlg_snap = dlg_hb.window().snapshot();
    let dlg_tb = dlg_snap.titlebar.as_ref().expect("dialog headerbar");
    assert!(
        dlg_tb
            .widget
            .get_style_context()
            .unwrap()
            .has_class("default-decoration")
    );

    // 4. DialogWindow (without header bar) inherits 20 px base window corners.
    let dlg_plain = DialogWindow::new(Some("Confirm"), false).expect("DialogWindow(plain)");
    assert_eq!(dlg_plain.window().corner_radii(420, 220), [20.0; 4]);

    // 5. MessageDialog inherits DialogWindow -> Window base corners.
    let msg = MessageDialog::new(
        None,
        MessageType::Info,
        MessageButtons::Ok,
        "Unified base window message",
    )
    .expect("MessageDialog");
    assert_eq!(msg.dialog().window().corner_radii(420, 220), [20.0; 4]);

    // 6. AboutDialog inherits Window base chrome.
    let about = AboutDialog::new().expect("AboutDialog");
    about.window().install_default_csd_titlebar().unwrap();
    assert_eq!(about.window().corner_radii(480, 360), [20.0; 4]);

    // 7. ColorChooserDialog, FileChooserDialog, FontChooserDialog all inherit DialogWindow -> Window.
    let color_chooser = ColorChooserDialog::new(Some("Pick Color"), None).expect("ColorChooserDialog");
    assert_eq!(color_chooser.window().corner_radii(480, 360), [20.0; 4]);

    let ctx = MainContext::new();
    let mime = FilterMimeDatabase::new();
    let file_chooser = FileChooserDialog::new(
        Some("Open File"),
        None,
        FileChooserAction::Open,
        ctx,
        mime,
        &[],
    )
    .expect("FileChooserDialog");
    assert_eq!(file_chooser.window().corner_radii(640, 480), [20.0; 4]);

    let font_chooser = FontChooserDialog::new(Some("Pick Font"), None, FontMap::new(Vec::new()))
        .expect("FontChooserDialog");
    assert_eq!(font_chooser.window().corner_radii(560, 420), [20.0; 4]);

    // 8. Assistant with header bar reuses Window::install_base_header_bar.
    let assistant = Assistant::with_environment(
        AssistantOptions {
            use_header_bar: Some(true),
            ..AssistantOptions::default()
        },
        None,
        None,
    )
    .expect("Assistant");
    assert_eq!(assistant.window().corner_radii(640, 480), [20.0; 4]);
    assert!(
        assistant
            .window()
            .widget()
            .get_style_context()
            .unwrap()
            .has_class("default-decoration")
    );

    // 9. ShortcutsWindow inherits Window base chrome.
    let shortcuts = ShortcutsWindow::new_attached(AcceleratorPolicy::default(), || 0)
        .expect("ShortcutsWindow");
    shortcuts.window().install_default_csd_titlebar().unwrap();
    assert_eq!(shortcuts.window().corner_radii(640, 480), [20.0; 4]);
}

#[test]
fn custom_titlebar_and_app_paintable_are_preserved_without_duplicate_decorations() {
    reset_globals();
    let win = Window::new();
    let custom = HeaderBar::new().unwrap();
    custom.set_title(Some("Custom App Bar")).unwrap();
    custom.set_show_close_button(true);
    win.set_titlebar(Some(&OwnedWidget::new(custom.clone())))
        .unwrap();

    // Custom titlebar MUST NOT receive default-decoration on the window or headerbar.
    assert!(
        !win.widget()
            .get_style_context()
            .unwrap()
            .has_class("default-decoration")
    );
    assert!(
        !custom
            .widget()
            .get_style_context()
            .unwrap()
            .has_class("default-decoration")
    );

    // Calling install_default_csd_titlebar MUST NOT replace or duplicate the custom titlebar.
    win.install_default_csd_titlebar().unwrap();
    let win_snap = win.snapshot();
    let current_tb = win_snap.titlebar.as_ref().expect("custom titlebar retained");
    let retained_hb = current_tb
        .object
        .downcast_ref::<HeaderBar>()
        .expect("retained custom HeaderBar");
    assert_eq!(retained_hb.title().as_deref(), Some("Custom App Bar"));

    // app_paintable suppresses default base chrome background painting.
    let painted_win = Window::new();
    painted_win.install_default_csd_titlebar().unwrap();
    painted_win.widget().set_app_paintable(true).unwrap();
    let surface = render_window_surface(&painted_win, 400, 200, ScaleFactor::new(1, 1).unwrap());
    // Content region below title bar remains transparent because app_paintable is true.
    let body_px = surface.pixel(200, 150).unwrap();
    assert_eq!(body_px.alpha, 0, "app_paintable window must not overwrite content pixels");
}

#[test]
fn ocaso_theme_and_reduced_motion_stay_independently_configurable() {
    reset_globals();
    let classic = WindowChromeStyle::classic_light();
    let dark = WindowChromeStyle::classic_dark();
    assert_ne!(classic.surface_top, dark.surface_top);
    assert_ne!(classic.titlebar_top, dark.titlebar_top);

    // Simulate Hexface Ocaso custom theme palette (warm sunset tones distinct from Classic Light).
    let mut ocaso = Theme::light();
    ocaso.palette.surfaces.window = ThemeColor::rgb(0xFF, 0xF1, 0xE6);
    ocaso.palette.surfaces.elevated = ThemeColor::rgb(0xF6, 0xD8, 0xC8);
    ocaso.palette.borders.focus_ring = ThemeColor::rgb(0xD9, 0x5B, 0x43);
    let ocaso_chrome = WindowChromeStyle::for_theme(&ocaso, &EffectSettings::full());
    assert_ne!(ocaso_chrome.surface_mid, classic.surface_mid);
    assert_ne!(ocaso_chrome.titlebar_top, classic.titlebar_top);
    assert_eq!(ocaso_chrome.focus_ring, RgbaPixel::new(0xD9, 0x5B, 0x43, 255));
    // Ocaso keeps identical unified geometry (20 px corners, 47 px bar, 27 px buttons).
    assert_eq!(ocaso_chrome.metrics, classic.metrics);

    // Reduced motion clamps transition duration to 0 and snaps animator immediately.
    set_reduced_motion(true);
    assert_eq!(WindowChromeMetrics::classic().effective_transition_ms(), 0);
    let mut anim = WindowChromeAnimator::default();
    assert!(!anim.is_animating());
    anim.set_hovered(WindowControlKind::Close, true, true);
    assert!(!anim.is_animating(), "reduced motion must snap without active animation ticks");
    assert_eq!(anim.hover_progress(WindowControlKind::Close), 1.0);
    let (fill, glyph) = anim.resolve_colors(&classic, WindowControlKind::Close, false);
    assert_eq!(fill, classic.close_fill_hover);
    assert_eq!(glyph, classic.close_glyph_hover);

    // Normal motion animates smoothly over 140 ms and stops at rest.
    set_reduced_motion(false);
    assert_eq!(WindowChromeMetrics::classic().effective_transition_ms(), 140);
    let mut smooth = WindowChromeAnimator::default();
    smooth.set_hovered(WindowControlKind::Minimize, true, false);
    assert!(smooth.is_animating());
    assert!(smooth.tick(70.0, false));
    let mid = smooth.hover_progress(WindowControlKind::Minimize);
    assert!(mid > 0.4 && mid < 1.0);
    assert!(!smooth.tick(100.0, false));
    assert!(!smooth.is_animating());
    assert_eq!(smooth.hover_progress(WindowControlKind::Minimize), 1.0);
    // Pressed state dims to 91% brightness while keeping glyphs opaque.
    let (pressed_fill, pressed_glyph) =
        smooth.resolve_colors(&classic, WindowControlKind::Minimize, true);
    assert!(pressed_fill.red < classic.button_fill_hover.red);
    assert_eq!(pressed_glyph.alpha, 255);
}

#[test]
fn headerbar_controls_keyboard_focus_non_resizable_rtl_and_gpu_draw_list() {
    reset_globals();
    let win = Window::new();
    win.set_title(Some("Título da janela")).unwrap();
    let bar = win
        .install_base_header_bar(Some("Título da janela"), true)
        .unwrap();
    attach_classic_sheet(&win);

    // Resizable window has 3 controls: Minimize, Maximize, Close — never keyboard-focusable!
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
    let controls = bar.window_controls();
    assert_eq!(controls.len(), 3);
    for (_, btn) in &controls {
        assert!(!btn.widget().can_focus(), "window decoration controls must not take keyboard focus");
        assert!(!btn.focus_on_click(), "window controls must not steal focus on click");
    }

    // Non-resizable window omits Maximize button (only Minimize and Close).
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
    .unwrap();
    let non_res = bar.window_controls();
    assert_eq!(non_res.len(), 2);
    assert!(non_res.iter().all(|(item, _)| item.action != Some(WindowControlRequest::Maximize)));

    // Maximized window swaps Maximize action to Restore.
    bar.synchronize_window_controls(
        HeaderBarDecorationContext {
            is_toplevel: true,
            sovereign: true,
            resizable: true,
            deletable: true,
            maximized: true,
            window_icon_available: false,
            application_menu_available: false,
            shell_shows_application_menu: false,
        },
        None,
    )
    .unwrap();
    let max_ctrls = bar.window_controls();
    assert!(max_ctrls.iter().any(|(item, _)| item.action == Some(WindowControlRequest::Restore)));

    // Verify GPU draw-list path produces non-empty GPU ops for the base window chrome.
    let dims = PixelDimensions::new(520, 260).unwrap();
    win.widget().show_all().unwrap();
    win.widget()
        .size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: 520,
            height: 260,
        })
        .unwrap();
    let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(dims.width(), dims.height(), dims.bounds())));
    let gpu_ctx = WidgetDrawContext::new(target, dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(gpu_list.clone());
    win.widget().draw_checked(&gpu_ctx).unwrap();
    assert!(
        !gpu_list.borrow().ops.is_empty(),
        "GPU draw list must receive unified base window chrome ops"
    );
}

#[test]
fn render_native_captures_across_scales_and_states() {
    reset_globals();
    let build_win = |title: &str, maximized: bool, rtl: bool, hover_idx: Option<usize>, focus_idx: Option<usize>| {
        let win = Window::new();
        win.set_title(Some(title)).unwrap();
        let bar = win.install_base_header_bar(Some(title), true).unwrap();
        if rtl {
            let _ = win.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft));
            bar.set_direction(WidgetLayoutDirection::RightToLeft);
            let _ = bar.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft));
        }
        if maximized {
            let _ = win.widget().get_style_context().unwrap().add_class("maximized");
        }
        bar.synchronize_window_controls(
            HeaderBarDecorationContext {
                is_toplevel: true,
                sovereign: true,
                resizable: true,
                deletable: true,
                maximized,
                window_icon_available: false,
                application_menu_available: false,
                shell_shows_application_menu: false,
            },
            None,
        )
        .unwrap();
        attach_classic_sheet(&win);
        let ctrls = bar.window_controls();
        if let Some(i) = hover_idx
            && let Some((_, btn)) = ctrls.get(i)
        {
            let _ = btn.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false);
        }
        if let Some(i) = focus_idx
            && let Some((_, btn)) = ctrls.get(i)
        {
            // Map before sending keyboard focus. Initial mapping resets focus visibility.
            win.widget().set_realized(true).unwrap();
            render_window_surface(&win, 520, 260, ScaleFactor::default());
            win.set_focus_visible(true).unwrap();
            let mut event = GdkEvent::new(GdkEventType::FocusChange);
            event.set_payload(GdkEventPayload::Focus { in_: true }).unwrap();
            btn.widget().send_focus_change(&event, true);
            assert!(btn.widget().has_visible_focus().unwrap());
        }
        win
    };

    for (label, scale) in [
        ("100", ScaleFactor::new(1, 1).unwrap()),
        ("150", ScaleFactor::new(3, 2).unwrap()),
        ("200", ScaleFactor::new(2, 1).unwrap()),
    ] {
        let restored = build_win("Título da janela", false, false, None, None);
        let surf = render_window_surface(&restored, 520, 260, scale);
        // Corner pixel (0, 0) outside the 20 px arc must be transparent!
        assert_eq!(surf.pixel(0, 0).unwrap().alpha, 0, "restored top-left corner must be transparent at {label}%");
        // A transparent corner alone can still be a staircase. Check every arc
        // against its physical silhouette, including low-coverage fringe pixels.
        let (w, h) = (surf.dimensions().width(), surf.dimensions().height());
        let r = scale.snap_edge(CLASSIC_CORNER_RADIUS_PX as i64).unwrap() as u32;
        let cuts = hex_toolkit::gdk_window::rounded_corner_cuts(w, h, [f64::from(r); 4]);
        for (right, bottom) in [(false, false), (true, false), (true, true), (false, true)] {
            let mut partial = 0;
            for y in 0..r {
                for x in 0..r {
                    let px = if right { w - 1 - x } else { x };
                    let py = if bottom { h - 1 - y } else { y };
                    let a = surf.pixel(px, py).unwrap().alpha;
                    let d = (f64::from(r - x) - 0.5).hypot(f64::from(r - y) - 0.5);
                    let expected = ((f64::from(r) + 0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
                    assert!(a <= expected, "overdraw at {px},{py} ({label}%)");
                    if expected > 0 {
                        assert!(!cuts.iter().any(|c| c.x() <= px as i64 && (px as i64) < c.right()
                            && c.y() <= py as i64 && (py as i64) < c.bottom()));
                    }
                    if scale.denominator() == 1 {
                        assert!(a.abs_diff(expected) <= 1, "coverage at {px},{py} ({label}%): {a} vs {expected}");
                    }
                    partial += u32::from(a > 0 && a < 255);
                }
            }
            assert!(partial >= r, "insufficient edge coverage at {label}%");
        }
        // Center body pixel must be opaque silver-gray surface (#FAFAFA..#EBEDEF).
        let mid = surf.pixel(surf.dimensions().width() / 2, surf.dimensions().height() * 2 / 3).unwrap();
        assert_eq!(mid.alpha, 255);
        assert!(mid.red >= 230 && mid.green >= 230 && mid.blue >= 230);
        save_capture_if_requested(&format!("restored_{label}"), &surf);

        let max_win = build_win("Título da janela", true, false, None, None);
        assert_eq!(max_win.corner_radii(520, 260), [0.0; 4]);
        let max_surf = render_window_surface(&max_win, 520, 260, scale);
        assert_eq!(
            max_surf.pixel(0, 0).unwrap().alpha,
            255,
            "maximized top-left corner must be square and opaque at {label}%"
        );
        save_capture_if_requested(&format!("maximized_{label}"), &max_surf);
    }

    // Close hover (red #C43D4A circle + white X) & Minimize keyboard focus ring.
    let close_hover = build_win("Título da janela", false, false, Some(2), Some(0));
    let close_surf = render_window_surface(&close_hover, 520, 260, ScaleFactor::new(2, 1).unwrap());
    save_capture_if_requested("hover_close_focus_min_200", &close_surf);
    close_hover.set_focus_visible(false).unwrap();
    let hidden = render_window_surface(&close_hover, 520, 260, ScaleFactor::new(2, 1).unwrap());
    assert!(close_surf.pixels() != hidden.pixels(), "focus ring must follow keyboard visibility");

    // Narrow compact mode (320 px <= 350 px) with long ellipsized title.
    let narrow = build_win("Título da janela muito longo para modo compacto", false, false, None, None);
    let narrow_surf = render_window_surface(&narrow, 320, 200, ScaleFactor::new(2, 1).unwrap());
    assert!(
        narrow
            .snapshot()
            .titlebar
            .as_ref()
            .unwrap()
            .widget
            .get_style_context()
            .unwrap()
            .has_class("compact"),
        "width <= 350 px must engage compact mode"
    );
    save_capture_if_requested("compact_320_200", &narrow_surf);

    // RTL mirrored window.
    let rtl = build_win("عنوان النافذة", false, true, None, None);
    let rtl_surf = render_window_surface(&rtl, 520, 260, ScaleFactor::new(2, 1).unwrap());
    save_capture_if_requested("rtl_520_200", &rtl_surf);
}

fn assert_rgb_near(actual: RgbaPixel, expected: (u8, u8, u8), tol: u8, label: &str) {
    assert_eq!(actual.alpha, 255, "{label}: expected opaque pixel, got {actual:?}");
    assert!(
        actual.red.abs_diff(expected.0) <= tol
            && actual.green.abs_diff(expected.1) <= tol
            && actual.blue.abs_diff(expected.2) <= tol,
        "{label}: expected rgb{expected:?} +/- {tol}, got rgb({}, {}, {})",
        actual.red,
        actual.green,
        actual.blue
    );
}

#[test]
fn silver_body_gradient_stops_partial_repaint_and_solid_fallback() {
    reset_globals();
    let make_empty = |maximized: bool| {
        let win = Window::new();
        win.set_title(Some("Título da janela")).unwrap();
        let bar = win.install_base_header_bar(Some("Título da janela"), true).unwrap();
        if maximized {
            let _ = win.widget().get_style_context().unwrap().add_class("maximized");
        }
        bar.synchronize_window_controls(
            HeaderBarDecorationContext {
                is_toplevel: true,
                sovereign: true,
                resizable: true,
                deletable: true,
                maximized,
                window_icon_available: false,
                application_menu_available: false,
                shell_shows_application_menu: false,
            },
            None,
        )
        .unwrap();
        attach_classic_sheet(&win);
        win
    };

    // 1. Two restored sizes + maximized: sample top (below divider highlight), middle, and bottom.
    let scale = ScaleFactor::new(1, 1).unwrap();
    for (w, h, maximized, tag) in [
        (520u32, 260u32, false, "restored_520x260"),
        (760u32, 440u32, false, "restored_760x440"),
        (520u32, 260u32, true, "maximized_520x260"),
    ] {
        let win = make_empty(maximized);
        let surf = render_window_surface(&win, w, h, scale);
        let cx = w / 2;
        let tb_h = CLASSIC_TITLEBAR_HEIGHT_PX;
        let rim = if maximized { 0 } else { 2 };
        let body_h = h - tb_h - rim;
        let top_px = surf.pixel(cx, tb_h + 2).unwrap();
        let mid_px = surf.pixel(cx, tb_h + body_h / 2).unwrap();
        let bot_px = surf.pixel(cx, h - rim - 2).unwrap();
        assert_rgb_near(top_px, (0xFB, 0xFC, 0xFD), 4, &format!("{tag} top"));
        assert_rgb_near(mid_px, (0xED, 0xF0, 0xF3), 4, &format!("{tag} mid"));
        assert_rgb_near(bot_px, (0xD6, 0xDB, 0xE2), 4, &format!("{tag} bottom"));
    }

    // 2. Partial redraw samples the exact same gradient as a full redraw (zero seams).
    let win = make_empty(false);
    let full = render_window_surface(&win, 520, 260, scale);
    let dims = PixelDimensions::new(520, 260).unwrap();
    let partial_clip = hex_toolkit::geometry::PixelRect::new(0, 140, 520, 120).unwrap();
    let partial_buf = Rc::new(RefCell::new(
        CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
    ));
    let ctx = WidgetDrawContext::new(partial_buf.clone(), partial_clip).with_direct_surface(true);
    win.widget().draw_checked(&ctx).unwrap();
    let partial = partial_buf.borrow();
    for y in [150u32, 200u32, 254u32] {
        assert_eq!(
            partial.pixel(260, y),
            full.pixel(260, y),
            "partial repaint must match full gradient at y={y}"
        );
    }

    // 3. Solid fallback when gradients are disabled (uniform #EDF0F3).
    set_effect_settings(EffectSettings::minimal());
    let flat_win = make_empty(false);
    let flat_surf = render_window_surface(&flat_win, 520, 260, scale);
    let flat_top = flat_surf.pixel(260, CLASSIC_TITLEBAR_HEIGHT_PX + 4).unwrap();
    let flat_bot = flat_surf.pixel(260, 254).unwrap();
    assert_rgb_near(flat_top, (0xED, 0xF0, 0xF3), 2, "solid fallback top");
    assert_rgb_near(flat_bot, (0xED, 0xF0, 0xF3), 2, "solid fallback bottom");
    reset_globals();
}

#[test]
fn narrow_native_resize_reflows_toolbar_and_repositions_footer() {
    use hex_toolkit::{box_layout::BoxOrientation, widget::WidgetState, widget_box::WidgetBox};

    let page = WidgetBox::new(BoxOrientation::Vertical, 0);
    let toolbar = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let items = [WidgetState::new(), WidgetState::new()];
    for item in &items {
        item.set_size_request(70, 20);
        item.show().unwrap();
        toolbar.pack_start(OwnedWidget::new(item.clone()), false, true, 0).unwrap();
    }
    let body = WidgetState::new();
    let footer = WidgetState::new();
    footer.set_size_request(40, 12);
    page.pack_start(OwnedWidget::new(toolbar.clone()), false, true, 0).unwrap();
    page.pack_start(OwnedWidget::new(body.clone()), true, true, 0).unwrap();
    page.pack_start(OwnedWidget::new(footer.clone()), false, true, 0).unwrap();
    page.widget().show_all().unwrap();
    for (width, height) in [(160, 100), (101, 80), (160, 100)] {
        page.widget().size_allocate(GdkRectangle { x: 0, y: 0, width, height }).unwrap();
        let [first, second] = items.each_ref().map(|i| i.allocation());
        assert_eq!(first.x + first.width, second.x);
        assert_eq!(second.x + second.width, width.min(140));
        assert_eq!(footer.allocation().y, height - 12);
        assert_eq!(body.allocation().height, height - 32);
    }
    page.widget().destroy();
}

#[test]
fn resize_requested_by_wrapping_child_survives_parent_allocation() {
    use hex_toolkit::{box_layout::BoxOrientation, widget::WidgetState, widget_box::WidgetBox};

    let page = WidgetBox::new(BoxOrientation::Vertical, 0);
    let text = WidgetState::new();
    let next = WidgetState::new();
    text.set_size_request(1, 20);
    page.pack_start(OwnedWidget::new(text.clone()), false, true, 0).unwrap();
    page.pack_start(OwnedWidget::new(next.clone()), true, true, 0).unwrap();
    page.widget().show_all().unwrap();
    let child = text.downgrade();
    text.connect_size_allocate(move |area| {
        child.upgrade().unwrap().set_size_request(1, if area.width < 120 { 40 } else { 20 });
    }).unwrap();

    for (width, expected) in [(160, 20), (100, 40), (160, 20)] {
        let bounds = GdkRectangle { x: 0, y: 0, width, height: 90 };
        page.widget().size_allocate(bounds).unwrap();
        // The second pass has identical outer bounds but new row measurements.
        page.widget().size_allocate(bounds).unwrap();
        assert_eq!(next.allocation().y, expected);
        assert_eq!(text.allocation().height, expected);
    }
    page.widget().destroy();
}

#[test]
fn headerbar_variants_preserve_actions_and_window_controls() {
    use hex_toolkit::{Button, HeaderBarVariant, RcHandle};
    reset_globals();
    let win = Window::new();
    win.set_title(Some("Field notes")).unwrap();
    let bar = win.install_base_header_bar(Some("Field notes"), true).unwrap();
    assert_eq!(bar.variant(), HeaderBarVariant::FlatActions);
    let new = Button::new("New");
    let find = Button::new("Find");
    new.widget().show().unwrap();
    find.widget().show().unwrap();
    bar.pack_start(&OwnedWidget::new(new.clone())).unwrap();
    bar.pack_end(&OwnedWidget::new(find.clone())).unwrap();
    attach_classic_sheet(&win);
    let render = || render_window_surface(&win, 560, 116, ScaleFactor::new(1, 1).unwrap());
    let flat = render();
    let title = bar.snapshot().builtin_title.unwrap().display.widget;
    let r = title.allocation();
    assert!((2 * r.x + r.width - 560).abs() <= 1, "{r:?}");
    let left = new.widget().allocation();
    let right = find.widget().allocation();
    assert!(left.x > 0 && left.x + left.width < r.x && r.x + r.width < right.x);
    let controls = bar.window_controls();
    assert_eq!(controls.len(), 3);
    let minimize = controls[0].1.widget().allocation();
    assert!(right.x + right.width < minimize.x);
    assert_eq!(minimize.height, CLASSIC_BUTTON_DIAMETER_PX as i32);
    bar.set_variant(HeaderBarVariant::TitleOnly).unwrap();
    let extra = Button::new("More");
    extra.widget().show().unwrap();
    let id = bar.pack_end(&OwnedWidget::new(extra.clone())).unwrap();
    let plain = render();
    assert!(plain.pixels() != flat.pixels());
    for b in [&new, &find, &extra] {
        assert!(b.widget().is_visible() && !b.widget().is_child_visible());
    }
    assert_eq!(controls[0].1.widget().allocation(), minimize);
    assert!(controls[0].1.ptr_eq(&bar.window_controls()[0].1));
    bar.remove(id).unwrap();
    assert!(extra.widget().is_child_visible());
    bar.set_variant(HeaderBarVariant::FlatActions).unwrap();
    assert!(new.widget().is_child_visible() && find.widget().is_child_visible());
    assert!(render().pixels() == flat.pixels(), "restoring actions changed the header");

    bar.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    render();
    assert_eq!(new.widget().allocation().x, 560 - left.x - left.width);
    assert_eq!(find.widget().allocation().x, 560 - right.x - right.width);
    bar.set_title(Some("Field notes from an unusually long trip to the mountains")).unwrap();
    render_window_surface(&win, 320, 116, ScaleFactor::default());
    let narrow = title.allocation();
    let start = new.widget().allocation();
    let end = find.widget().allocation();
    assert!(end.x + end.width <= narrow.x && narrow.x + narrow.width <= start.x, "{end:?} {narrow:?} {start:?}");
    let style = bar.widget().get_style_context().unwrap();
    assert!(style.has_class("compact"));
    bar.set_variant(HeaderBarVariant::TitleOnly).unwrap();
    render_window_surface(&win, 320, 116, ScaleFactor::default());
    bar.set_variant(HeaderBarVariant::FlatActions).unwrap();
    render();
    assert!(!style.has_class("compact"));
    win.widget().destroy();
}

fn field_notes_menu() -> hex_toolkit::ApplicationMenu {
    use hex_toolkit::{ApplicationMenu, ApplicationMenuEntry, application::ApplicationMenuItem};
    let save = ApplicationMenuEntry::Item(ApplicationMenuItem { label: "Save As…".into(), submenu: None })
        .with_accelerator("<Control><Shift>s".into());
    let file = ApplicationMenu::from_entries(None, vec![save]).unwrap();
    ApplicationMenu::new(None, vec![ApplicationMenuItem { label: "File".into(), submenu: Some(file) }]).unwrap()
}

#[test]
fn application_window_keeps_content_flush_with_optional_menu() {
    use hex_toolkit::{HeaderBarVariant, Label, RcHandle};
    reset_globals();
    let app = Application::new(None, &ApplicationRuntime::default()).unwrap();
    app.register().unwrap();
    let view = ApplicationWindow::new(&app).unwrap();
    let win = view.window();
    win.set_title(Some("Field notes")).unwrap();
    let header = view.header_bar().unwrap();
    assert_eq!(header.title().as_deref(), Some("Field notes"));
    assert_eq!(header.variant(), HeaderBarVariant::FlatActions);
    let note = Label::new("Lake trail");
    view.set_child(Some(&OwnedWidget::new(note.clone()))).unwrap();
    attach_classic_sheet(&win);
    let render = || {
        render_window_surface(&win, 560, 340, ScaleFactor::default());
        view.content().widget().allocation()
    };
    let empty = render();
    let h = header.widget().allocation();
    assert_eq!(empty.y, h.y + h.height);
    assert!(view.menubar().is_none());
    let model = field_notes_menu();
    app.set_menubar(Some(model.clone())).unwrap();
    let with = render();
    let bar = view.menubar().unwrap();
    let m = bar.widget().allocation();
    assert!(m.height > 0);
    assert_eq!(m.y, empty.y);
    assert_eq!(with.y, m.y + m.height);
    assert_eq!(with.height + m.height, empty.height);
    app.set_menubar(Some(model)).unwrap();
    view.set_show_menubar(true).unwrap();
    assert!(view.menubar().unwrap().widget().ptr_eq(&bar.widget()));
    view.set_show_menubar(false).unwrap();
    assert!(view.menubar().is_none());
    assert_eq!(render(), empty);
    view.set_show_menubar(true).unwrap();
    assert_eq!(render(), with);
    app.set_menubar(None).unwrap();
    assert_eq!(render(), empty);
    assert!(view.child().unwrap().widget_state().ptr_eq(&note.widget()));
    assert!(view.header_bar().unwrap().ptr_eq(&header));
    assert_ne!(view.get_id(), 0);
    win.widget().destroy();
    assert!(app.get_windows().is_empty());
}

#[test]
#[ignore = "requires a native display, run under xvfb-run"]
fn application_window_native_file_menu() {
    use hex_toolkit::{GdkNativeDisplayManager, toolkit_init::GtkInitialization};
    use std::time::{Duration, Instant};
    let runtime = ApplicationRuntime::with_display_manager(&GdkNativeDisplayManager::new());
    let init = GtkInitialization::new(&runtime);
    let timeout = Duration::from_secs(5);
    let mut args = vec!["app-window-test".into()];
    assert!(runtime.context().wait_future(init.init_check(&mut args), timeout).unwrap());
    let app = Application::new(None, &runtime).unwrap();
    app.register().unwrap();
    app.set_menubar(Some(field_notes_menu())).unwrap();
    let view = ApplicationWindow::new(&app).unwrap();
    let win = view.window();
    win.set_accept_focus(false);
    win.set_default_size(560, 340);
    let bar = view.menubar().unwrap();
    let file = bar.shell().items()[0].clone();
    let menu = file.get_submenu().unwrap();
    let save = menu.shell().items()[0].clone();
    let count = Rc::new(std::cell::Cell::new(0));
    let calls = count.clone();
    save.connect_activate(move |_| calls.set(calls.get() + 1));
    win.widget().show_all().unwrap();
    let wait = |name: &str, condition: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < timeout, "timed out waiting for {name}");
            runtime.main_loop().main_iteration_do(false).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    wait("menu bar", &|| file.widget().get_mapped());
    bar.shell().select_first(true).unwrap();
    wait("File popup", &|| menu.widget().get_mapped() && save.widget().get_mapped());
    menu.shell().activate_item(&save, true).unwrap();
    wait("popup dismissal", &|| !menu.widget().get_mapped());
    assert_eq!(count.get(), 1);
    win.widget().destroy();
}

#[test]
fn about_navigation_uses_optional_pages_in_both_styles() -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::AboutDialogStyle::{Buttons, Tabs};
    let about = AboutDialog::new()?;
    assert_eq!(about.style(), Tabs);
    assert!(about.window().titlebar().is_some());
    about.set_program_name(Some("Field notes"))?;
    about.widget().show_all()?;
    assert!(!about.content().unwrap().switcher.widget().is_visible());
    about.set_authors(Some(&["Alice"]))?;
    about.set_license(Some(&"License text\n".repeat(50)))?;
    for style in [Tabs, Buttons] {
        about.set_style(style)?;
        let c = about.content().unwrap();
        about.widget().show_all()?;
        assert!(c.switcher.widget().is_visible());
        assert!(!c.version_label.widget().is_visible());
        assert_eq!(c.stack.visible_child_name().as_deref(), Some("main"));
        for page in ["credits", "license", "main"] {
            let p = c.stack.child_by_name(page).unwrap();
            let radio = c.switcher.button(p.id).unwrap();
            radio.button().clicked()?;
            assert!(radio.is_active());
            assert_eq!(c.stack.visible_child_name().as_deref(), Some(page));
            assert!(about.credits_initialized());
            about.window().render_offscreen_surface(500, 430, ScaleFactor::new(3, 2)?)?;
        }
    }
    let c = about.content().unwrap();
    c.stack.set_visible_child_name("license")?;
    about.set_style(Tabs)?;
    assert_eq!(about.content().unwrap().stack.visible_child_name().as_deref(), Some("license"));
    about.set_license(None)?;
    about.set_authors(None)?;
    let c = about.content().unwrap();
    assert!(!c.switcher.widget().is_visible());
    let extra = hex_toolkit::Label::new("System");
    extra.widget().show()?;
    let id = c.stack.add_titled(OwnedWidget::new(extra), "system".into(), "System".into())?;
    assert!(c.switcher.widget().is_visible());
    c.switcher.button(id).unwrap().button().clicked()?;
    assert_eq!(c.stack.visible_child_name().as_deref(), Some("system"));
    about.set_style(Buttons)?;
    let c = about.content().unwrap();
    assert_eq!(c.stack.visible_child_name().as_deref(), Some("system"));
    c.close_button.clicked()?;
    assert!(!about.widget().is_visible());
    assert_eq!(c.stack.visible_child_name().as_deref(), Some("main"));
    Ok(())
}
