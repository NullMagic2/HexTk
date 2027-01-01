use super::*;
use crate::color::RgbProfile;
use crate::css::CssState;
use crate::gdk_desktop::GdkDisplay;
use crate::geometry::PixelDimensions;
use crate::image::ImagePixels;
use crate::style_context::StylePropertyValue;
use crate::surface::{CpuSurface, RgbaPixel};
use crate::theme::{AccentColor, StyleEngine};
use crate::vector_path::PathPoint;
use crate::vector_render::{
    VectorGradientSpread, VectorImageExtend, VectorImageFilter, VectorImageInterpolation,
    VectorImagePaint, VectorLinearGradient,
};
use crate::vector_transform::VectorTransform;
use crate::widget::WidgetState;
use crate::widget_path::WidgetPathState;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

static GLOBAL_EFFECT_TEST_LOCK: Mutex<()> = Mutex::new(());

fn hash_of(key: EffectCacheKey) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

fn make_screen() -> (GdkScreen, StyleEnvironment) {
    let display = GdkDisplay::new(":98").unwrap();
    (
        GdkScreen::new(&display, 0, ":98.0").unwrap(),
        StyleEnvironment::new(),
    )
}

fn bound_context(
    screen: &GdkScreen,
    env: &StyleEnvironment,
    node: &str,
    classes: &[&str],
) -> (WidgetState, StyleContext) {
    let widget = WidgetState::new();
    let ctx = StyleContext::new(&widget, node, None, classes, CssState::default()).unwrap();
    ctx.set_screen(Some(screen), Some(env));
    (widget, ctx)
}

#[test]
fn fx12_transparency_retains_opacity_skips_backdrop_when_off_and_keeps_text_opaque() {
    let panel = ThemeColor::from_hex(0xefeff4);
    let ink = ThemeColor::rgba(23, 32, 46, 180);

    let tr_on = TransparencyEffect::new(true, 0.72);
    assert!(tr_on.should_sample_backdrop());
    assert!(!tr_on.is_effectively_opaque());
    assert!((tr_on.effective_opacity() - 0.72).abs() < 1e-6);
    assert_eq!(tr_on.effective_text_opacity(), 1.0);
    assert_eq!(tr_on.resolve_text_color(ink).0.alpha, u8::MAX);
    assert_eq!(tr_on.resolve_surface_color(panel).0.alpha, 184);

    // Turning Off resolves to 1.0 opaque surface and skips backdrop sampling while retaining 0.72.
    let tr_off = tr_on.with_enabled(false);
    assert!(!tr_off.should_sample_backdrop());
    assert!(tr_off.is_effectively_opaque());
    assert_eq!(tr_off.effective_opacity(), 1.0);
    assert!((tr_off.saved_opacity() - 0.72).abs() < 1e-6);
    assert_eq!(tr_off.resolve_surface_color(panel), panel.with_alpha(u8::MAX));
    assert_eq!(tr_off.resolve_text_color(ink).0.alpha, u8::MAX);

    // Toggling Off -> On restores exact saved partial opacity.
    let restored = tr_off.with_enabled(true);
    assert_eq!(restored, tr_on);
    assert!((restored.effective_opacity() - 0.72).abs() < 1e-6);
    assert!(restored.should_sample_backdrop());

    // Sanitization clamps out-of-range and NaN values safely; 1.0 opacity also skips backdrop.
    let opaque_on = TransparencyEffect::new(true, 1.4);
    assert_eq!(opaque_on.effective_opacity(), 1.0);
    assert!(!opaque_on.should_sample_backdrop());
    assert_eq!(
        TransparencyEffect::new(true, f32::NAN).effective_opacity(),
        0.78
    );
}

#[test]
fn fx13_blur_short_circuits_passes_when_off_without_breaking_transparency() {
    let settings_on = EffectSettings::full()
        .with_transparency(TransparencyEffect::new(true, 0.74))
        .with_blur(BlurEffect::new(
            true,
            32.0,
            BlurQuality::High,
            BlurBackdropSource::LiveBackdrop,
        ));
    assert!(settings_on.should_sample_backdrop());
    assert!(settings_on.should_blur_backdrop());
    assert_eq!(settings_on.effective_blur().effective_radius_px(), 32.0);
    assert_eq!(settings_on.effective_blur().effective_passes(), 3);

    // Turning blur Off keeps translucent opacity usable with zero blur passes.
    let blur_off = settings_on.with_blur(settings_on.blur.with_enabled(false));
    assert_eq!(blur_off.effective_blur().effective_radius_px(), 0.0);
    assert_eq!(blur_off.effective_blur().effective_passes(), 0);
    assert!(!blur_off.effective_blur().needs_blur_pass());
    assert!(!blur_off.should_blur_backdrop());
    assert!(blur_off.should_sample_backdrop());
    assert!((blur_off.effective_transparency().effective_opacity() - 0.74).abs() < 1e-6);

    // Toggling Off -> On restores radius, quality, and source.
    let blur_restored = blur_off.with_blur(blur_off.blur.with_enabled(true));
    assert_eq!(blur_restored.blur, settings_on.blur);
    assert_eq!(blur_restored.effective_blur().effective_passes(), 3);
    assert_eq!(
        blur_restored.effective_blur().source,
        BlurBackdropSource::LiveBackdrop
    );
}

#[test]
fn fx14_frost_separates_tint_and_diffusion_from_blur_opacity_and_reflections() {
    let base = ThemeColor::rgba(30, 38, 60, 200);
    let tint = ThemeColor::rgb(238, 243, 255);
    let settings = EffectSettings::full()
        .with_frost(FrostEffect::new(true, 0.60, 0.45))
        .with_blur(BlurEffect::new(
            true,
            24.0,
            BlurQuality::Medium,
            BlurBackdropSource::SampledWallpaper,
        ));

    let frosted = settings.effective_frost().resolve_surface_fill(base, tint);
    assert_ne!(frosted, base);
    assert_eq!(frosted.0.alpha, base.0.alpha);
    assert!(settings.effective_frost().sample_diffusion_grain(17, 29).abs() > 0.0);

    // Turning frost Off resolves to clean flat base fill without changing blur, opacity, or text contrast.
    let frost_off = settings.with_frost(settings.frost.with_enabled(false));
    assert!(!frost_off.effective_frost().needs_frost_pass());
    assert_eq!(
        frost_off.effective_frost().resolve_surface_fill(base, tint),
        base
    );
    assert_eq!(frost_off.effective_frost().sample_diffusion_grain(17, 29), 0.0);
    assert_eq!(frost_off.effective_blur().effective_radius_px(), 24.0);
    assert_eq!(
        frost_off.effective_transparency().effective_opacity(),
        settings.effective_transparency().effective_opacity()
    );
    assert_eq!(
        frost_off.frost.with_enabled(true),
        FrostEffect::new(true, 0.60, 0.45)
    );
}

#[test]
fn fx15_reflections_preserve_shape_and_accent_when_off_and_restore_saved_gloss() {
    let accent = AccentColor::VIOLET.base();
    let refl_on = ReflectionEffect::new(true, 0.80, 0.75);
    assert!(refl_on.needs_reflection_pass());
    let glossy = refl_on.apply_specular(accent, 0.5);
    assert_ne!(glossy, accent);
    assert_eq!(glossy.0.alpha, accent.0.alpha);

    let refl_off = refl_on.with_enabled(false);
    assert_eq!(refl_off.effective_strength(), 0.0);
    assert_eq!(refl_off.effective_brightness(), 0.0);
    assert!(!refl_off.needs_reflection_pass());
    assert_eq!(refl_off.apply_specular(accent, 0.5), accent);

    let restored = refl_off.with_enabled(true);
    assert_eq!(restored, refl_on);
    assert_eq!(restored.apply_specular(accent, 0.5), glossy);
}

#[test]
fn fx16_shadows_negotiate_single_owner_never_double_draw_and_skip_when_off() {
    let shadow = ShadowEffect::new(true, 20.0, 2.0, 4.0, 0.55);
    assert!(shadow.needs_shadow_pass());

    for support in [
        CompositorShadowSupport::ClientSideOnly,
        CompositorShadowSupport::ServerSideFramesOnly,
        CompositorShadowSupport::ServerSideAll,
        CompositorShadowSupport::Unsupported,
    ] {
        for role in [
            ShadowSurfaceRole::WindowFrame,
            ShadowSurfaceRole::Panel,
            ShadowSurfaceRole::Popup,
        ] {
            let client = shadow.should_draw_client_shadow(role, support);
            let server = shadow.should_request_server_shadow(role, support);
            assert!(
                !(client && server),
                "double shadow drawn for {role:?} on {support:?}"
            );
        }
    }

    assert_eq!(
        shadow.negotiate_role_ownership(
            ShadowSurfaceRole::WindowFrame,
            CompositorShadowSupport::ServerSideFramesOnly
        ),
        ShadowOwnership::ServerSide
    );
    assert_eq!(
        shadow.negotiate_role_ownership(
            ShadowSurfaceRole::Popup,
            CompositorShadowSupport::ServerSideFramesOnly
        ),
        ShadowOwnership::ClientSide
    );
    assert_eq!(
        shadow.negotiate_role_ownership(
            ShadowSurfaceRole::Popup,
            CompositorShadowSupport::ServerSideAll
        ),
        ShadowOwnership::ServerSide
    );

    // Turning Off skips shadow pass across every role and compositor mode while retaining params.
    let off = shadow.with_enabled(false);
    assert!(!off.needs_shadow_pass());
    assert_eq!(off.effective_radius_px(), 0.0);
    assert_eq!(off.effective_offset(), (0.0, 0.0));
    assert_eq!(off.effective_strength(), 0.0);
    assert_eq!(
        off.negotiate_ownership(CompositorShadowSupport::ClientSideOnly),
        ShadowOwnership::None
    );
    assert_eq!(
        off.negotiate_ownership(CompositorShadowSupport::ServerSideAll),
        ShadowOwnership::None
    );
    assert_eq!(off.with_enabled(true), shadow);
}

#[test]
fn fx17_gradients_collapse_to_solid_midpoint_when_off_and_leave_images_untouched() {
    let stops = [
        GradientStop::new(0.0, ThemeColor::rgb(20, 40, 200)),
        GradientStop::new(1.0, ThemeColor::rgb(100, 200, 240)),
    ];
    let grad_on = GradientEffect::new(true, 0.85, 135.0);
    assert!(grad_on.needs_gradient_pass());
    let resolved_on = grad_on.resolve_gradient_stops(&stops);
    assert_eq!(resolved_on.len(), 2);
    assert_ne!(resolved_on[0].color, resolved_on[1].color);

    let grad_off = grad_on.with_enabled(false);
    assert!(!grad_off.needs_gradient_pass());
    let collapsed = grad_off.resolve_gradient_stops(&stops);
    assert_eq!(collapsed.len(), 1);
    let expected_mid = ThemeColor::rgb(60, 120, 220);
    assert_eq!(collapsed[0].color, expected_mid);
    assert_eq!(grad_off.sample_gradient(&stops, 0.0), expected_mid);
    assert_eq!(grad_off.sample_gradient(&stops, 0.5), expected_mid);
    assert_eq!(grad_off.sample_gradient(&stops, 1.0), expected_mid);

    // VectorPaint::LinearGradient collapses to Solid when Off, while VectorPaint::Image stays Image!
    let vstops = vec![
        VectorGradientStop {
            offset: 0.0,
            color: stops[0].color.profiled(),
        },
        VectorGradientStop {
            offset: 1.0,
            color: stops[1].color.profiled(),
        },
    ];
    let linear = VectorPaint::LinearGradient(
        VectorLinearGradient::new(
            PathPoint::new(0.0, 0.0).unwrap(),
            PathPoint::new(100.0, 0.0).unwrap(),
            VectorGradientSpread::Pad,
            vstops,
        )
        .unwrap(),
    );
    match grad_off.resolve_vector_paint(&linear) {
        VectorPaint::Solid(c) => assert_eq!(ThemeColor::from(c), expected_mid),
        other => panic!("expected collapsed Solid paint, got {other:?}"),
    }

    let dims = PixelDimensions::new(4, 4).unwrap();
    let surf = CpuSurface::new(dims, RgbaPixel::new(12, 99, 210, 255)).unwrap();
    let pixels = Arc::new(ImagePixels::new(surf, RgbProfile::Srgb));
    let img_paint = VectorPaint::Image(
        VectorImagePaint::new(
            pixels.clone(),
            dims.bounds(),
            VectorTransform::from_scale(ScaleFactor::default()),
            VectorImageExtend::Pad,
            VectorImageFilter::Bilinear,
            VectorImageInterpolation::LinearLight,
        )
        .unwrap(),
    );
    match grad_off.resolve_vector_paint(&img_paint) {
        VectorPaint::Image(preserved) => {
            assert!(Arc::ptr_eq(preserved.pixels(), &pixels));
        }
        other => panic!("image content must remain untouched, got {other:?}"),
    }

    assert_eq!(grad_off.with_enabled(true), grad_on);
}

#[test]
fn fx18_corners_resolve_zero_when_off_and_keep_hit_masks_pixel_aligned_across_scales() {
    let logical = PixelRect::new(8, 12, 120, 44).unwrap();
    let scales = [
        ScaleFactor::new(1, 1).unwrap(), // 100%
        ScaleFactor::new(5, 4).unwrap(), // 125%
        ScaleFactor::new(2, 1).unwrap(), // 200%
    ];

    let corners_on = CornerEffect::new(true, Some(10.0));
    let corners_off = corners_on.with_enabled(false);
    assert_eq!(corners_off.custom_radius_px, Some(10.0));

    for scale in scales {
        assert_eq!(corners_off.resolve_radius_px(8.0, scale), 0);
        assert_eq!(corners_off.resolve_device_radius_f32(8.0, scale), 0.0);

        let snapped = corners_off.snap_device_bounds(logical, scale).unwrap();
        let square_mask = corners_off
            .resolve_hit_region_scanlines(logical, 8.0, scale)
            .unwrap();
        assert_eq!(square_mask, vec![snapped]);

        let rounded_r = corners_on.resolve_radius_px(8.0, scale);
        assert!(rounded_r >= 10);
        let rounded_mask = corners_on
            .resolve_hit_region_scanlines(logical, 8.0, scale)
            .unwrap();
        assert!(rounded_mask.len() > 1);
        // Every scanline must stay strictly within the snapped physical bounds.
        for rect in &rounded_mask {
            assert!(rect.x() >= snapped.x());
            assert!(rect.right() <= snapped.right());
            assert!(rect.y() >= snapped.y());
            assert!(rect.bottom() <= snapped.bottom());
        }
    }

    assert_eq!(corners_off.with_enabled(true), corners_on);
}

#[test]
fn fx19_border_highlights_vanish_when_off_while_preserving_functional_focus_outlines() {
    let theme = Theme::dark().with_accent(AccentColor::TEAL);
    let card = theme.palette.surfaces.card;

    let rim_on = BorderHighlightEffect::new(true, 1.5, 0.70);
    assert!(rim_on.needs_rim_pass());
    assert_eq!(rim_on.effective_rim_thickness(), 1.5);
    assert!(rim_on.resolve_rim_color(card).is_some());

    let rim_off = rim_on.with_enabled(false);
    assert!(!rim_off.needs_rim_pass());
    assert_eq!(rim_off.effective_rim_thickness(), 0.0);
    assert_eq!(rim_off.resolve_rim_color(card), None);

    // Functional keyboard focus outline MUST remain visible even when decorative rims & master effects are Off!
    assert!(rim_off.preserve_focus_outline());
    let focus = rim_off.resolve_focus_outline(&theme, true).unwrap();
    assert_eq!(focus.color, theme.palette.borders.focus_ring);
    assert!(focus.width_px >= 1.0);
    assert!(rim_off.resolve_focus_outline(&theme, false).is_none());

    let master_off = EffectSettings::off();
    let focus_master_off = master_off
        .effective_border_highlights()
        .resolve_focus_outline(&theme, true)
        .unwrap();
    assert_eq!(focus_master_off, focus);
    assert_eq!(rim_off.with_enabled(true), rim_on);
}

#[test]
fn fx20_glow_operates_independently_of_reflections_and_selection_color() {
    let theme = Theme::light().with_accent(AccentColor::CRIMSON);
    let selection_color = theme.resolved_accent.soft;
    let glow_tint = theme.resolved_accent.hover;

    let settings = EffectSettings::full()
        .with_reflections(ReflectionEffect::new(false, 0.85, 1.0))
        .with_glow(GlowEffect::new(true, 0.80, 20.0));
    assert!(!settings.effective_reflections().needs_reflection_pass());
    assert!(settings.effective_glow().needs_glow_pass());
    assert_eq!(settings.effective_glow().effective_intensity(), 0.80);
    assert_eq!(settings.effective_glow().effective_spread_px(), 20.0);

    let lit = settings
        .effective_glow()
        .apply_glow(selection_color, glow_tint, 0.6);
    assert_ne!(lit, selection_color);

    let glow_off = settings.with_glow(settings.glow.with_enabled(false));
    assert!(!glow_off.effective_glow().needs_glow_pass());
    assert_eq!(glow_off.effective_glow().effective_intensity(), 0.0);
    assert_eq!(glow_off.effective_glow().effective_spread_px(), 0.0);
    assert_eq!(
        glow_off
            .effective_glow()
            .apply_glow(selection_color, glow_tint, 0.6),
        selection_color
    );
    assert_eq!(glow_off.glow.with_enabled(true), settings.glow);
}

#[test]
fn fx21_hover_resolves_instantly_preserves_focus_and_active_when_off_and_never_highlights_disabled()
{
    let theme = Theme::light().with_accent(AccentColor::BLUE);
    let hover_on = HoverEffect::new(true, 0.90, true);
    let hover_off = hover_on.with_enabled(false);

    let normal = hover_on.resolve_control_state(&theme, ControlInteractionState::default());
    let hovered_on = hover_on.resolve_control_state(
        &theme,
        ControlInteractionState {
            hovered: true,
            ..Default::default()
        },
    );
    assert!(hovered_on.hover_applied);
    assert_ne!(hovered_on.fill, normal.fill);

    // Hover Off: hovered control matches normal fill, while focused & active states resolve normally.
    let hovered_off = hover_off.resolve_control_state(
        &theme,
        ControlInteractionState {
            hovered: true,
            ..Default::default()
        },
    );
    assert!(!hovered_off.hover_applied);
    assert_eq!(hovered_off.fill, normal.fill);

    let focused_off = hover_off.resolve_control_state(
        &theme,
        ControlInteractionState {
            hovered: true,
            focused: true,
            ..Default::default()
        },
    );
    assert!(focused_off.show_focus_ring);
    assert_eq!(focused_off.border, theme.palette.borders.focus_ring);

    let active_off = hover_off.resolve_control_state(
        &theme,
        ControlInteractionState {
            hovered: true,
            active: true,
            ..Default::default()
        },
    );
    assert_eq!(active_off.fill, theme.resolved_accent.soft);
    assert_eq!(active_off.foreground, theme.resolved_accent.on_soft);

    // Disabled controls NEVER highlight even if hovered, active, and focused are all set.
    for hv in [hover_on, hover_off] {
        let disabled = hv.resolve_control_state(
            &theme,
            ControlInteractionState {
                hovered: true,
                focused: true,
                active: true,
                disabled: true,
            },
        );
        assert!(!disabled.hover_applied);
        assert!(!disabled.show_focus_ring);
        assert_eq!(disabled.fill, theme.palette.surfaces.window);
        assert_eq!(disabled.foreground, theme.palette.text.disabled);
    }

    assert_eq!(hover_off.with_enabled(true), hover_on);
}

#[test]
fn fx22_inactive_windows_leave_foreground_and_buffers_unaltered_and_report_capabilities_honestly()
{
    let dims = PixelDimensions::new(2, 2).unwrap();
    let pixel = RgbaPixel::new(210, 80, 140, 255);
    let client_surface = CpuSurface::new(dims, pixel).unwrap();
    let client_pixels = ImagePixels::new(client_surface, RgbProfile::DisplayP3);
    let before_pixel = client_pixels.surface().pixel(0, 0).unwrap();
    let before_profile = client_pixels.profile();

    let effect = InactiveWindowEffect::new(true, 0.18, 0.75);

    // Foreground window is always 1.0 opaque / 1.0 saturated regardless of backend capability.
    let fg = effect.resolve_window(true, BackendColorCapability::FULL_SHADER);
    assert_eq!((fg.opacity, fg.dim_factor, fg.saturation), (1.0, 0.0, 1.0));
    assert!(!fg.dimming_applied && !fg.saturation_applied);
    assert!(fg.preserves_client_buffer_and_icc);

    // Full shader backend applies both dimming and desaturation to inactive windows.
    let bg_gpu = effect.resolve_window(false, BackendColorCapability::FULL_SHADER);
    assert!(bg_gpu.dimming_applied && bg_gpu.saturation_applied);
    assert!(!bg_gpu.saturation_unsupported && !bg_gpu.dimming_unsupported);
    assert!((bg_gpu.opacity - 0.82).abs() < 1e-6);
    assert!((bg_gpu.saturation - 0.75).abs() < 1e-6);

    // Dimming-only backend applies dimming and honestly reports unsupported saturation.
    let bg_x11 = effect.resolve_window(false, BackendColorCapability::DIMMING_ONLY);
    assert!(bg_x11.dimming_applied);
    assert!(!bg_x11.saturation_applied);
    assert!(bg_x11.saturation_unsupported);
    assert_eq!(bg_x11.saturation, 1.0);
    assert!((bg_x11.opacity - 0.82).abs() < 1e-6);

    // Client pixel buffer and DisplayP3 ICC/RGB profile remain 100% untouched.
    assert_eq!(client_pixels.surface().pixel(0, 0).unwrap(), before_pixel);
    assert_eq!(client_pixels.profile(), before_profile);

    // Toggling Off -> On restores exact dim_strength and saturation.
    let off = effect.with_enabled(false);
    let bg_off = off.resolve_window(false, BackendColorCapability::FULL_SHADER);
    assert_eq!((bg_off.opacity, bg_off.saturation), (1.0, 1.0));
    assert!(!bg_off.saturation_unsupported);
    assert_eq!(off.with_enabled(true), effect);
}

#[test]
fn master_off_overrides_all_eleven_effects_and_collapses_to_canonical_cache_key() {
    let s100 = ScaleFactor::new(1, 1).unwrap();
    let s125 = ScaleFactor::new(5, 4).unwrap();

    let custom_a = EffectSettings::full()
        .with_transparency(TransparencyEffect::new(true, 0.62))
        .with_blur(BlurEffect::new(
            true,
            44.0,
            BlurQuality::High,
            BlurBackdropSource::LiveBackdrop,
        ))
        .with_glow(GlowEffect::new(true, 0.95, 36.0));
    let custom_b = EffectSettings::balanced()
        .with_transparency(TransparencyEffect::new(true, 0.91))
        .with_blur(BlurEffect::new(
            true,
            8.0,
            BlurQuality::Low,
            BlurBackdropSource::SampledWallpaper,
        ))
        .with_corners(CornerEffect::new(true, Some(18.0)));

    let off_a = custom_a.with_enabled(false);
    let off_b = custom_b.with_enabled(false);
    let mut manual_all_off = custom_a;
    manual_all_off.transparency.enabled = false;
    manual_all_off.blur.enabled = false;
    manual_all_off.frost.enabled = false;
    manual_all_off.reflections.enabled = false;
    manual_all_off.shadows.enabled = false;
    manual_all_off.gradients.enabled = false;
    manual_all_off.corners.enabled = false;
    manual_all_off.border_highlights.enabled = false;
    manual_all_off.glow.enabled = false;
    manual_all_off.hover.enabled = false;
    manual_all_off.inactive_windows.enabled = false;

    assert!(!off_a.has_any_active_effect());
    assert!(!off_a.should_sample_backdrop());
    assert!(!off_a.should_blur_backdrop());

    // All Off configurations collapse to one identical canonical EffectCacheKey & hash!
    let key_off_a = off_a.cache_key(s100, EffectRendererMode::Vulkan);
    let key_off_b = off_b.cache_key(s100, EffectRendererMode::Vulkan);
    let key_manual_off = manual_all_off.cache_key(s100, EffectRendererMode::Vulkan);
    assert!(key_off_a.is_all_off());
    assert_eq!(key_off_a, key_off_b);
    assert_eq!(key_off_a, key_manual_off);
    assert_eq!(hash_of(key_off_a), hash_of(key_off_b));

    // Scale and renderer mode still partition cache keys cleanly.
    assert_ne!(
        key_off_a,
        off_a.cache_key(s125, EffectRendererMode::Vulkan)
    );
    assert_ne!(key_off_a, off_a.cache_key(s100, EffectRendererMode::Cpu));

    // Re-enabling master switch restores every individual toggle & parameter losslessly.
    assert_eq!(off_a.with_enabled(true), custom_a);
    assert_eq!(off_b.with_enabled(true), custom_b);
    assert_ne!(
        custom_a.cache_key(s100, EffectRendererMode::Vulkan),
        custom_b.cache_key(s100, EffectRendererMode::Vulkan)
    );
}

#[test]
fn live_effect_engine_updates_css_provider_and_notifies_subscribers_without_polling() {
    let _guard = GLOBAL_EFFECT_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _ = crate::theme::set_theme(Theme::light());
    let _ = set_effect_settings(EffectSettings::full());

    let (screen, env) = make_screen();
    let style_engine = StyleEngine::new(Theme::light());
    style_engine.bind_screen(&env, &screen);

    let effect_engine = default_effect_engine();
    effect_engine.bind_screen(&env, &screen);
    assert!(effect_engine.css_provider().take_unhandled_error().is_none());

    let (_bw, button_ctx) = bound_context(&screen, &env, "button", &[]);
    assert_eq!(
        button_ctx
            .get_property("border-radius", WidgetPathState::NORMAL)
            .unwrap(),
        StylePropertyValue::Length(8.0)
    );

    let observed = Rc::new(RefCell::new(Vec::new()));
    let obs_clone = observed.clone();
    let sub_id = subscribe_effects(move |change| {
        obs_clone.borrow_mut().push((
            change.generation,
            change.previous.enabled,
            change.current.enabled,
            change.current.effective_corners().enabled,
        ));
    });

    let gen0 = effect_generation();
    // Idempotent set does not increment generation or fire duplicate callbacks.
    assert!(!set_effect_settings(current_effect_settings()));
    assert_eq!((effect_generation(), observed.borrow().len()), (gen0, 0));

    // Turn corners Off via update_effect_settings: CSS border-radius immediately becomes 0px.
    assert!(update_effect_settings(|mut s| {
        s.corners.enabled = false;
        s
    }));
    assert!(effect_engine.css_provider().take_unhandled_error().is_none());
    let gen1 = effect_generation();
    assert_eq!(gen1, gen0 + 1);
    assert_eq!(
        button_ctx
            .get_property("border-radius", WidgetPathState::NORMAL)
            .unwrap(),
        StylePropertyValue::Length(0.0)
    );

    // Validate every built-in preset produces zero CSS parse errors.
    for preset in [
        EffectSettings::balanced(),
        EffectSettings::minimal(),
        EffectSettings::off(),
        EffectSettings::full().with_corners(CornerEffect::new(true, Some(14.0))),
    ] {
        assert!(set_effect_settings(preset));
        assert!(effect_engine.css_provider().take_unhandled_error().is_none());
        assert!(preset.to_stylesheet(&Theme::dark(), EFFECT_PROVIDER_PRIORITY).is_ok());
    }
    assert_eq!(
        button_ctx
            .get_property("border-radius", WidgetPathState::NORMAL)
            .unwrap(),
        StylePropertyValue::Length(14.0)
    );

    // Master Off forces button border-radius to 0px while keeping focus outline color intact!
    assert!(set_effects_enabled(false));
    assert_eq!(
        button_ctx
            .get_property("border-radius", WidgetPathState::NORMAL)
            .unwrap(),
        StylePropertyValue::Length(0.0)
    );
    assert_eq!(
        button_ctx
            .get_border_color(WidgetPathState::FOCUSED)
            .unwrap()
            .to_pixel(),
        Theme::light().palette.borders.focus_ring.pixel()
    );

    assert!(unsubscribe_effects(sub_id));
    assert!(!unsubscribe_effects(sub_id));
    let count_after_unsub = observed.borrow().len();
    assert!(set_effects_enabled(true));
    assert_eq!(observed.borrow().len(), count_after_unsub);

    // Restore defaults cleanly.
    let _ = set_effect_settings(EffectSettings::full());
}
