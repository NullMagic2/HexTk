use super::*;
use crate::css::CssState;
use crate::gdk_desktop::GdkDisplay;
use crate::style_context::StylePropertyValue;
use crate::widget::{Button, WidgetState};
use crate::widget_layout::WidgetLayoutAxis;
use crate::widget_path::WidgetPathState;
use std::sync::Mutex;

pub(super) static GLOBAL_TEST_LOCK: Mutex<()> = Mutex::new(());

fn make_screen() -> (GdkScreen, StyleEnvironment) {
    let display = GdkDisplay::new(":99").unwrap();
    (GdkScreen::new(&display, 0, ":99.0").unwrap(), StyleEnvironment::new())
}

fn bound_context(screen: &GdkScreen, env: &StyleEnvironment, node: &str, classes: &[&str]) -> (WidgetState, StyleContext) {
    let widget = WidgetState::new();
    let ctx = StyleContext::new(&widget, node, None, classes, CssState::default()).unwrap();
    ctx.set_screen(Some(screen), Some(env));
    (widget, ctx)
}

#[test]
fn fx06_single_surface_and_text_token_change_propagates_to_rust_and_css() {
    let (screen, env) = make_screen();
    let engine = StyleEngine::new(Theme::light());
    engine.bind_screen(&env, &screen);
    assert!(engine.css_provider().take_unhandled_error().is_none());

    let (_dw, dialog_ctx) = bound_context(&screen, &env, "messagedialog", &[]);
    let (_cw, cal_ctx) = bound_context(&screen, &env, "calendar", &["calendar"]);
    let (_pw, panel_ctx) = bound_context(&screen, &env, "box", &["hextk-panel"]);

    let (elevated, popup, panel, ink) = (
        ThemeColor::from_hex(0xe5daf7),
        ThemeColor::from_hex(0xfbf0f6),
        ThemeColor::from_hex(0xe8effa),
        ThemeColor::from_hex(0x13294b),
    );
    engine.update_theme(|mut t| {
        t.palette.surfaces.elevated = elevated;
        t.palette.surfaces.popup = popup;
        t.palette.surfaces.panel = panel;
        t.palette.text.primary = ink;
        t
    });

    let resolved = engine.theme();
    assert_eq!(resolved.token_color("surface_elevated"), Some(elevated));
    assert_eq!(resolved.token_color("text.primary"), Some(ink));
    let css = resolved.to_css();
    assert!(css.contains("@define-color surface_elevated #e5daf7;"));
    assert!(css.contains("@define-color text_primary #13294b;"));

    assert_eq!(dialog_ctx.get_background_color(WidgetPathState::NORMAL).unwrap(), elevated.profiled());
    assert_eq!(cal_ctx.get_background_color(WidgetPathState::NORMAL).unwrap(), popup.profiled());
    assert_eq!(panel_ctx.get_background_color(WidgetPathState::NORMAL).unwrap(), panel.profiled());
    for ctx in [&dialog_ctx, &cal_ctx, &panel_ctx] {
        assert_eq!(ctx.get_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ink.pixel());
        assert_eq!(ctx.theme_pixel("surface_panel").unwrap(), Some(panel.pixel()));
    }
}

#[test]
fn fx07_accent_resolution_guarantees_contrast_and_preserves_warning_destructive() {
    let accents = [
        AccentColor::BLUE,
        AccentColor::ROSE,
        AccentColor::VIOLET,
        AccentColor::CRIMSON,
        AccentColor::from_hex(0xf4fc66),
        AccentColor::from_hex(0x161233),
    ];
    for variant in ThemeVariant::ALL {
        let (screen, env) = make_screen();
        let base_theme = Theme::for_variant(variant);
        let baseline_status = base_theme.palette.status;
        let engine = StyleEngine::new(base_theme);
        engine.bind_screen(&env, &screen);

        let (_cw, cta_ctx) = bound_context(&screen, &env, "button", &["suggested-action"]);
        let (_dw, danger_ctx) = bound_context(&screen, &env, "button", &["destructive-action"]);
        let (_ww, warn_ctx) = bound_context(&screen, &env, "button", &["warning-action"]);
        let (_rw, row_ctx) = bound_context(&screen, &env, "row", &[]);

        for accent in accents {
            engine.set_accent(accent);
            let theme = engine.theme();
            let ra = theme.resolved_accent;
            assert!(ra.on_accent.contrast_ratio(ra.base) >= 4.5);
            assert!(ra.on_soft.contrast_ratio(ra.soft) >= 4.5);
            assert!(ra.focus_ring.contrast_ratio(theme.palette.surfaces.window) >= 3.0);
            assert_eq!(theme.palette.status, baseline_status);
            assert_ne!(theme.palette.status.warning, theme.palette.status.destructive);

            assert_eq!(cta_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ra.base.pixel());
            assert_eq!(cta_ctx.get_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ra.on_accent.pixel());
            assert_eq!(cta_ctx.get_border_color(WidgetPathState::FOCUSED).unwrap().to_pixel(), ra.focus_ring.pixel());
            assert_eq!(row_ctx.get_background_color(WidgetPathState::SELECTED).unwrap().to_pixel(), ra.soft.pixel());
            assert_eq!(danger_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), baseline_status.destructive.pixel());
            assert_eq!(warn_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), baseline_status.warning_bg.pixel());
        }
    }
}

#[test]
fn fx08_light_and_dark_presets_keep_accent_and_metrics_orthogonal() {
    assert_eq!(ThemeVariant::ALL.len(), 2);
    assert_eq!(ThemeVariant::parse("dark"), Some(ThemeVariant::Dark));
    assert_eq!(ThemeVariant::parse("light"), Some(ThemeVariant::Light));

    let custom_metrics = ThemeMetrics::compact().with_corner_radius(14.0).with_border_width(2.0);
    let custom_typo = ThemeTypography {
        font_family: "Noto Sans".to_owned(),
        base_size_pt: 12.0,
        title_size_pt: 17.0,
        mono_family: "JetBrains Mono".to_owned(),
    };
    let light = Theme::light()
        .with_accent(AccentColor::TEAL)
        .with_metrics(custom_metrics)
        .with_typography(custom_typo.clone());
    let dark = light.clone().with_variant(ThemeVariant::Dark);
    assert_eq!(dark.accent, AccentColor::TEAL);
    assert_eq!(dark.metrics, custom_metrics);
    assert_eq!(dark.typography, custom_typo);
    assert_eq!(dark.clone().with_variant(ThemeVariant::Light), light);
    assert!(light.palette.surfaces.window.relative_luminance() > dark.palette.surfaces.window.relative_luminance());
    for preset in [&light, &dark] {
        assert!(preset.palette.text.primary.contrast_ratio(preset.palette.surfaces.window) >= 7.0);
        assert_ne!(preset.palette.text.disabled, preset.palette.text.primary);
    }
}

#[test]
fn fx09_density_fractional_scales_and_corner_radii_preserve_hit_targets() {
    let (screen, env) = make_screen();
    let engine = StyleEngine::new(Theme::light());
    engine.bind_screen(&env, &screen);

    let button = Button::new("OK");
    button.widget().show_all().unwrap();
    button.widget().get_style_context().unwrap().set_screen(Some(&screen), Some(&env));

    for density in [ThemeDensity::Regular, ThemeDensity::Compact] {
        let expected_min = density.min_hit_target_px();
        for raw_radius in [-8.0, 0.0, 8.0, 24.0, 72.0] {
            let metrics = ThemeMetrics::regular().with_density(density).with_corner_radius(raw_radius);
            assert!((0.0..=MAX_THEME_CORNER_RADIUS_PX).contains(&metrics.corner_radius));
            if raw_radius <= 0.0 {
                assert_eq!((metrics.corner_radius, metrics.card_radius(), metrics.dialog_radius()), (0.0, 0.0, 0.0));
            }
            assert!(metrics.effective_hit_target() >= expected_min);
            for (scale_f64, ratio) in [
                (1.0, ScaleFactor::new(1, 1).unwrap()),
                (1.25, ScaleFactor::new(5, 4).unwrap()),
                (1.5, ScaleFactor::new(3, 2).unwrap()),
                (2.0, ScaleFactor::new(2, 1).unwrap()),
            ] {
                let s1 = metrics.scaled(scale_f64);
                assert_eq!(s1, metrics.scaled_for(ratio));
                assert!(s1.logical_min_hit_target >= expected_min);
                assert!(s1.min_hit_target_px >= (f64::from(expected_min) * scale_f64).round() as i32);
                assert!(s1.focus_ring_width_px >= 1.0);
            }

            engine.set_metrics(metrics);
            let size = button.widget().preferred_axis(WidgetLayoutAxis::Vertical, -1).unwrap();
            assert!(
                size.minimum >= expected_min && size.natural >= expected_min,
                "button size ({}, {}) < {expected_min}",
                size.minimum,
                size.natural
            );
            let ctx = button.widget().get_style_context().unwrap();
            assert_eq!(
                ctx.get_property("border-radius", WidgetPathState::NORMAL).unwrap(),
                StylePropertyValue::Length(metrics.corner_radius.round())
            );
        }
    }
}

#[test]
fn fx10_live_light_dark_light_updates_in_place_and_notifies_subscribers() {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = set_theme(Theme::light());

    let (screen, env) = make_screen();
    let engine = default_style_engine();
    env.bind_style_engine(&screen, &engine);

    let (entry_widget, entry_ctx) = bound_context(&screen, &env, "entry", &[]);
    let (_menu_widget, menu_ctx) = bound_context(&screen, &env, "menu", &[]);
    entry_ctx.set_state_flags(WidgetPathState::DIR_LTR.union(WidgetPathState::FOCUSED));
    let entry_id_before = entry_ctx.id();

    let invalidations = Rc::new(Cell::new(0_u32));
    let inv_clone = invalidations.clone();
    let _ctx_handler = entry_ctx.connect_changed(move |_| inv_clone.set(inv_clone.get() + 1));

    let observed = Rc::new(RefCell::new(Vec::new()));
    let obs_clone = observed.clone();
    let sub_id = subscribe(move |c| {
        obs_clone.borrow_mut().push((c.generation, c.previous.variant, c.current.variant));
    });

    let gen0 = theme_generation();
    assert!(!set_theme(current_theme()));
    assert_eq!((theme_generation(), observed.borrow().len()), (gen0, 0));

    assert!(set_theme_variant(ThemeVariant::Dark));
    let gen1 = theme_generation();
    assert_eq!(gen1, gen0 + 1);
    assert_eq!(menu_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ThemePalette::dark().surfaces.popup.pixel());
    assert_eq!(entry_ctx.get_background_color(WidgetPathState::FOCUSED).unwrap().to_pixel(), ThemePalette::dark().surfaces.inset.pixel());
    assert!(!entry_widget.is_destroyed());
    assert_eq!(entry_ctx.id(), entry_id_before);
    assert!(entry_ctx.get_state().contains(WidgetPathState::FOCUSED));

    assert!(set_theme_variant(ThemeVariant::Light));
    let gen2 = theme_generation();
    assert_eq!(gen2, gen1 + 1);
    assert_eq!(menu_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ThemePalette::light().surfaces.popup.pixel());
    assert_eq!(
        *observed.borrow(),
        vec![(gen1, ThemeVariant::Light, ThemeVariant::Dark), (gen2, ThemeVariant::Dark, ThemeVariant::Light)]
    );
    assert!(invalidations.get() >= 2);

    assert!(unsubscribe(sub_id));
    assert!(!unsubscribe(sub_id));
    assert!(set_accent(AccentColor::VIOLET));
    assert_eq!((theme_generation(), observed.borrow().len()), (gen2 + 1, 2));

    let _ = set_theme(Theme::light());
}
