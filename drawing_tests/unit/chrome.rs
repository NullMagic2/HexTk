use super::*;
use crate::effects::{
    BlurBackdropSource, BlurEffect, BlurQuality, CornerEffect, EffectRendererMode, FrostEffect,
    GlowEffect, GradientEffect, HoverEffect, ReflectionEffect, ShadowEffect,
    TransparencyEffect,
};
use crate::error::ErrorKind;
use crate::theme::AccentColor;
use std::cell::Cell;

fn sample_key(
    theme: &Theme,
    effects: &EffectSettings,
    scale_milli: u32,
    backdrop_hash: u64,
    role: ChromeSurfaceRole,
    (width, height): (u32, u32),
    depends_on_backdrop: bool,
) -> ChromeCacheKey {
    let scale = scale_factor_from_milli(scale_milli);
    ChromeCacheKey {
        theme_hash: hash_theme(theme),
        scale_milli,
        backdrop_hash,
        is_gpu: false,
        effects: effects.cache_key(scale, EffectRendererMode::Cpu),
        role,
        width,
        height,
        variant_bits: u32::from(role.code()),
        depends_on_backdrop,
    }
}

#[test]
fn warm_reopen_hits_cache_with_zero_rerenders() {
    let theme = Theme::light();
    let effects = EffectSettings::full();
    let mut cache = ChromeSurfaceCache::new();
    assert_eq!(cache.max_entries(), 96);
    assert_eq!(cache.max_bytes(), 32 * 1024 * 1024);

    let popup_spec =
        resolve_glass_chrome(&theme, &effects, ChromeSurfaceRole::PopupSheet, 1_000);
    let pill_spec = resolve_pill_chrome(
        &theme,
        &effects,
        PillVariant::ActiveIndicator,
        ChromeInteractionState::Selected,
        1_000,
    );
    let popup_key = sample_key(
        &theme,
        &effects,
        1_000,
        0xABCD_1234,
        ChromeSurfaceRole::PopupSheet,
        (240, 160),
        true,
    );
    let pill_key = sample_key(
        &theme,
        &effects,
        1_000,
        0xABCD_1234,
        ChromeSurfaceRole::Pill,
        (112, 38),
        false,
    );

    let render_calls = Cell::new(0_u32);
    let first_popup = cache
        .get_or_render(popup_key, || {
            render_calls.set(render_calls.get() + 1);
            render_chrome_box(
                popup_spec.background,
                popup_spec.border,
                popup_spec.corner_radius_px,
                popup_spec.top_highlight_alpha,
                240,
                160,
            )
        })
        .unwrap();
    let first_pill = cache
        .get_or_render(pill_key, || {
            render_calls.set(render_calls.get() + 1);
            render_chrome_box(
                pill_spec.background,
                pill_spec.border,
                pill_spec.pill_radius_px,
                pill_spec.specular_alpha,
                112,
                38,
            )
        })
        .unwrap();
    assert_eq!(render_calls.get(), 2);

    // Simulate popup close + warm re-open: zero re-renders and pointer-identical Arcs.
    render_calls.set(0);
    for _ in 0..5 {
        let warm_popup = cache
            .get_or_render(popup_key, || {
                render_calls.set(render_calls.get() + 1);
                unreachable!("warm popup re-open must not re-render");
            })
            .unwrap();
        let warm_pill = cache
            .get_or_render(pill_key, || {
                render_calls.set(render_calls.get() + 1);
                unreachable!("warm pill re-open must not re-render");
            })
            .unwrap();
        assert!(Arc::ptr_eq(&first_popup, &warm_popup));
        assert!(Arc::ptr_eq(&first_pill, &warm_pill));
    }
    assert_eq!(render_calls.get(), 0);
    let stats = cache.stats();
    assert_eq!(stats.misses, 2);
    assert_eq!(stats.hits, 10);
    assert_eq!(stats.evictions, 0);
    assert_eq!(stats.resident_entries, 2);
}

#[test]
fn targeted_backdrop_invalidation_preserves_opaque_pill_and_progress_entries() {
    let theme = Theme::dark().with_accent(AccentColor::TEAL);
    let effects = EffectSettings::full();
    let mut cache = ChromeSurfaceCache::new();

    let backdrop_sheet_old = sample_key(
        &theme,
        &effects,
        1_000,
        101,
        ChromeSurfaceRole::PopupSheet,
        (120, 80),
        true,
    );
    let backdrop_panel_new = sample_key(
        &theme,
        &effects,
        1_000,
        202,
        ChromeSurfaceRole::PanelBar,
        (120, 32),
        true,
    );
    let opaque_pill = sample_key(
        &theme,
        &effects,
        1_000,
        101,
        ChromeSurfaceRole::Pill,
        (96, 36),
        false,
    );
    let opaque_progress = sample_key(
        &theme,
        &effects,
        1_000,
        101,
        ChromeSurfaceRole::ProgressFill,
        (140, 12),
        false,
    );

    for key in [
        backdrop_sheet_old,
        backdrop_panel_new,
        opaque_pill,
        opaque_progress,
    ] {
        cache
            .get_or_render(key, || {
                render_chrome_box(
                    ThemeColor::rgb(40, 90, 140),
                    ThemeColor::rgb(80, 130, 180),
                    6,
                    64,
                    key.width,
                    key.height,
                )
            })
            .unwrap();
    }
    assert_eq!(cache.len(), 4);

    // Switching backdrop to hash 202 evicts ONLY backdrop_sheet_old (hash 101, depends_on_backdrop=true).
    let evicted = cache.invalidate_backdrop(202);
    assert_eq!(evicted, 1);
    assert!(!cache.contains(&backdrop_sheet_old));
    assert!(cache.contains(&backdrop_panel_new));
    assert!(cache.contains(&opaque_pill));
    assert!(cache.contains(&opaque_progress));

    // Even when queried with the new backdrop hash 202, opaque entries still hit without re-rendering!
    let mut opaque_pill_after = opaque_pill;
    opaque_pill_after.backdrop_hash = 202;
    let rerendered = Cell::new(false);
    cache
        .get_or_render(opaque_pill_after, || {
            rerendered.set(true);
            render_chrome_box(ThemeColor::BLACK, ThemeColor::WHITE, 0, 0, 96, 36)
        })
        .unwrap();
    assert!(!rerendered.get());
    assert_eq!(cache.stats().invalidations, 1);
}

#[test]
fn lru_entry_and_byte_budget_eviction_across_scale_switches() {
    let theme = Theme::light();
    let effects = EffectSettings::balanced();

    // Each 100x50 surface consumes 100 * 50 * 4 = 20_000 bytes.
    // Cap byte budget to 50_000 bytes (at most 2 surfaces resident at once) and 3 entries.
    let mut byte_bounded = ChromeSurfaceCache::with_limits(3, 50_000);
    let scales = [1_000_u32, 1_250, 1_500, 2_000];
    let keys: Vec<ChromeCacheKey> = scales
        .iter()
        .map(|&s| {
            sample_key(
                &theme,
                &effects,
                s,
                0,
                ChromeSurfaceRole::Tile,
                (100, 50),
                false,
            )
        })
        .collect();

    // Insert 100% and 125% (40_000 bytes <= 50_000 bytes).
    for &k in &keys[..2] {
        byte_bounded
            .get_or_render(k, || {
                render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 8, 40, 100, 50)
            })
            .unwrap();
    }
    assert_eq!(byte_bounded.len(), 2);
    assert_eq!(byte_bounded.resident_bytes(), 40_000);

    // Touch 100% so 125% becomes the least-recently-used entry.
    assert!(byte_bounded.get(&keys[0]).is_some());

    // Insert 150% -> exceeds 50_000 bytes, must deterministically evict 125% (keeping 100% and 150%).
    byte_bounded
        .get_or_render(keys[2], || {
            render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 12, 40, 100, 50)
        })
        .unwrap();
    assert!(byte_bounded.contains(&keys[0]));
    assert!(!byte_bounded.contains(&keys[1]));
    assert!(byte_bounded.contains(&keys[2]));
    assert!(byte_bounded.resident_bytes() <= 50_000);

    // Insert 200% -> evicts 100%, keeping 150% and 200%.
    byte_bounded
        .get_or_render(keys[3], || {
            render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 16, 40, 100, 50)
        })
        .unwrap();
    assert!(!byte_bounded.contains(&keys[0]));
    assert!(byte_bounded.contains(&keys[2]));
    assert!(byte_bounded.contains(&keys[3]));
    assert_eq!(byte_bounded.stats().evictions, 2);

    // Entry-count eviction check when byte budget is ample.
    let mut entry_bounded = ChromeSurfaceCache::with_limits(2, 4 * 1024 * 1024);
    for &k in &keys {
        entry_bounded
            .get_or_render(k, || {
                render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 4, 0, 16, 16)
            })
            .unwrap();
        assert!(entry_bounded.len() <= 2);
    }
    assert!(!entry_bounded.contains(&keys[0]));
    assert!(!entry_bounded.contains(&keys[1]));
    assert!(entry_bounded.contains(&keys[2]));
    assert!(entry_bounded.contains(&keys[3]));
    assert_eq!(entry_bounded.stats().evictions, 2);
}

#[test]
fn master_off_collapses_effect_cache_key_and_zeroes_chrome_effects() {
    let theme = Theme::dark().with_accent(AccentColor::VIOLET);
    let custom_a = EffectSettings::full()
        .with_transparency(TransparencyEffect::new(true, 0.55))
        .with_blur(BlurEffect::new(
            true,
            48.0,
            BlurQuality::High,
            BlurBackdropSource::LiveBackdrop,
        ))
        .with_frost(FrostEffect::new(true, 0.90, 0.70))
        .with_reflections(ReflectionEffect::new(true, 0.95, 0.90))
        .with_shadows(ShadowEffect::new(true, 32.0, 4.0, 8.0, 0.85))
        .with_gradients(GradientEffect::new(true, 0.85, 135.0))
        .with_corners(CornerEffect::new(true, Some(18.0)))
        .with_glow(GlowEffect::new(true, 0.95, 36.0))
        .with_hover(HoverEffect::new(true, 0.80, true))
        .with_enabled(false);
    let custom_b = EffectSettings::balanced()
        .with_corners(CornerEffect::new(true, Some(6.0)))
        .with_enabled(false);

    let scale = scale_factor_from_milli(1_500);
    let key_a = custom_a.cache_key(scale, EffectRendererMode::Cpu);
    let key_b = custom_b.cache_key(scale, EffectRendererMode::Cpu);
    assert_eq!(key_a, key_b);
    assert!(key_a.is_all_off());

    let glass = resolve_glass_chrome(&theme, &custom_a, ChromeSurfaceRole::PopupSheet, 1_500);
    assert_eq!(glass.corner_radius_px, 0);
    assert_eq!(glass.blur_radius_px, 0);
    assert_eq!(glass.blur_passes, 0);
    assert_eq!(glass.frost_tint_strength, 0.0);
    assert_eq!(glass.frost_diffusion, 0.0);
    assert_eq!(glass.top_highlight_alpha, 0);
    assert_eq!(glass.shadow_radius_px, 0);
    assert_eq!(glass.shadow_alpha, 0);
    assert!(!glass.samples_backdrop);
    assert_eq!(glass.background.pixel().alpha, u8::MAX);

    let pill = resolve_pill_chrome(
        &theme,
        &custom_a,
        PillVariant::Accent,
        ChromeInteractionState::Focused,
        1_500,
    );
    assert_eq!(pill.pill_radius_px, 0);
    assert!(!pill.has_gradient);
    assert_eq!(pill.gradient_top, pill.background);
    assert_eq!(pill.gradient_bottom, pill.background);
    assert_eq!(pill.specular_alpha, 0);
    assert_eq!(pill.glow_radius_px, 0);
    assert_eq!(pill.glow_alpha, 0);
    // Functional focus ring must remain active even when master effects are Off (`FX19`).
    assert!(pill.focus_ring.is_some());

    let progress = resolve_progress_chrome(&theme, &custom_a, 0.65, Some(0.4), 1_500);
    assert_eq!(progress.corner_radius_px, 0);
    assert!(!progress.has_fill_gradient);
    assert_eq!(progress.fill_gradient_top, progress.fill_bg);
    assert_eq!(progress.fill_gradient_bottom, progress.fill_bg);
    assert_eq!(progress.glint_center, None);
    assert_eq!(progress.glint_alpha, 0);
}

#[test]
fn theme_tokens_propagate_across_glass_pill_and_progress_specs() {
    let effects = EffectSettings::full();
    let light_blue = Theme::light().with_accent(AccentColor::BLUE);
    let dark_amber = Theme::dark().with_accent(AccentColor::AMBER);

    let glass_light =
        resolve_glass_chrome(&light_blue, &effects, ChromeSurfaceRole::PanelBar, 1_000);
    let glass_dark =
        resolve_glass_chrome(&dark_amber, &effects, ChromeSurfaceRole::PanelBar, 2_000);
    assert_ne!(glass_light.background, glass_dark.background);
    assert_ne!(glass_light.border, glass_dark.border);
    assert!(glass_dark.corner_radius_px > glass_light.corner_radius_px);
    assert!(glass_dark.blur_radius_px > glass_light.blur_radius_px);

    let pill_blue = resolve_pill_chrome(
        &light_blue,
        &effects,
        PillVariant::Accent,
        ChromeInteractionState::Normal,
        1_000,
    );
    let pill_amber = resolve_pill_chrome(
        &dark_amber,
        &effects,
        PillVariant::Accent,
        ChromeInteractionState::Normal,
        1_000,
    );
    let pill_destructive = resolve_pill_chrome(
        &dark_amber,
        &effects,
        PillVariant::Destructive,
        ChromeInteractionState::Normal,
        1_000,
    );
    assert_ne!(pill_blue.background, pill_amber.background);
    assert_ne!(pill_amber.background, pill_destructive.background);
    assert!(pill_blue.has_gradient);
    assert!(pill_blue.specular_alpha > 0);
    assert!(pill_blue.glow_radius_px > 0);
    assert_eq!(pill_blue.text.pixel().alpha, u8::MAX);

    let prog_clamped_low = resolve_progress_chrome(&light_blue, &effects, -0.5, Some(0.5), 1_000);
    let prog_clamped_high =
        resolve_progress_chrome(&dark_amber, &effects, 1.75, Some(0.5), 2_000);
    assert_eq!(prog_clamped_low.fraction, 0.0);
    assert_eq!(prog_clamped_low.fill_width_px(200), 0);
    assert_eq!(prog_clamped_low.glint_center, None);
    assert_eq!(prog_clamped_high.fraction, 1.0);
    assert_eq!(prog_clamped_high.fill_width_px(200), 200);
    assert_eq!(prog_clamped_high.track_bg, dark_amber.palette.surfaces.inset);
    assert_ne!(prog_clamped_low.fill_bg, prog_clamped_high.fill_bg);
    assert!(prog_clamped_high.glint_band_px(200).is_some());
}

#[test]
fn targeted_theme_scale_effects_and_renderer_invalidations_evict_precisely() {
    let light = Theme::light();
    let dark = Theme::dark();
    let fx_full = EffectSettings::full();
    let fx_min = EffectSettings::minimal();
    let mut cache = ChromeSurfaceCache::new();

    let k_base = sample_key(
        &light,
        &fx_full,
        1_000,
        0,
        ChromeSurfaceRole::Pill,
        (80, 32),
        false,
    );
    let mut k_dark = k_base;
    k_dark.theme_hash = hash_theme(&dark);
    let mut k_scale = k_base;
    k_scale.scale_milli = 2_000;
    let mut k_fx = k_base;
    k_fx.effects = fx_min.cache_key(ScaleFactor::default(), EffectRendererMode::Cpu);
    let mut k_gpu = k_base;
    k_gpu.is_gpu = true;

    for key in [k_base, k_dark, k_scale, k_fx, k_gpu] {
        cache
            .get_or_render(key, || {
                render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 4, 32, 80, 32)
            })
            .unwrap();
    }
    assert_eq!(cache.len(), 5);

    // Renderer switch to CPU (`is_gpu == false`) evicts only `k_gpu`.
    assert_eq!(cache.invalidate_renderer(false), 1);
    assert!(!cache.contains(&k_gpu));
    assert_eq!(cache.len(), 4);

    // Scale switch to 1000 evicts only `k_scale`.
    assert_eq!(cache.invalidate_scale(1_000), 1);
    assert!(!cache.contains(&k_scale));
    assert_eq!(cache.len(), 3);

    // Effects update to `fx_full` evicts only `k_fx`.
    assert_eq!(cache.invalidate_effects(k_base.effects), 1);
    assert!(!cache.contains(&k_fx));
    assert_eq!(cache.len(), 2);

    // Theme switch to `light` evicts only `k_dark`, leaving `k_base` untouched.
    assert_eq!(cache.invalidate_theme(k_base.theme_hash), 1);
    assert!(!cache.contains(&k_dark));
    assert!(cache.contains(&k_base));
    assert_eq!(cache.len(), 1);
}

#[test]
fn render_chrome_box_handles_rounded_square_and_invalid_dimensions() {
    let err = render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 8, 0, 0, 24).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidGeometry);

    let fill = ThemeColor::rgb(30, 100, 200);
    let border = ThemeColor::rgb(10, 40, 90);

    // Square corners (`corner_radius_px == 0`) keep outer corner pixels opaque.
    let square = render_chrome_box(fill, border, 0, 90, 40, 24).unwrap();
    assert_eq!(square.pixel(0, 0), Some(border.pixel()));
    assert_eq!(square.pixel(20, 12), Some(fill.pixel()));
    // Top inner highlight row (`y = 1`) is brighter than the interior fill.
    assert!(square.pixel(20, 1).unwrap().red > fill.pixel().red);

    // Rounded corners (`corner_radius_px == 10`) leave the exterior corner `(0, 0)` transparent.
    let rounded = render_chrome_box(fill, border, 10, 90, 40, 24).unwrap();
    assert_eq!(rounded.pixel(0, 0).unwrap().alpha, 0);
    assert_eq!(rounded.pixel(20, 12), Some(fill.pixel()));
}
