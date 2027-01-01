use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn decode_dwm_abgr_and_argb_colors() {
    // 0xAABBGGRR: alpha=0xFF, blue=0xCC, green=0x66, red=0x11 -> rgb(0x11, 0x66, 0xCC)
    let abgr = decode_dwm_abgr_accent(0xFFCC_6611);
    assert_eq!(abgr, ThemeColor::rgb(0x11, 0x66, 0xCC));
    assert_eq!(abgr.pixel().alpha, 255);

    // Even semi-transparent input alpha becomes opaque ThemeColor.
    let abgr_low_alpha = decode_dwm_abgr_accent(0x4012_3456);
    assert_eq!(abgr_low_alpha, ThemeColor::rgb(0x56, 0x34, 0x12));

    // 0xAARRGGBB: alpha=0xC4, red=0x00, green=0x78, blue=0xD7 -> Windows blue #0078D7
    let argb = decode_dwm_argb_colorization(0xC400_78D7);
    assert_eq!(argb, ThemeColor::rgb(0x00, 0x78, 0xD7));
    assert_eq!(argb.pixel().alpha, 255);
}

#[test]
fn relevant_setting_change_filtering() {
    assert!(is_relevant_setting_change(None));
    assert!(is_relevant_setting_change(Some("")));
    assert!(is_relevant_setting_change(Some("   ")));
    assert!(is_relevant_setting_change(Some("ImmersiveColorSet")));
    assert!(is_relevant_setting_change(Some("immersivecolorset")));
    assert!(is_relevant_setting_change(Some("VisualEffects")));
    assert!(is_relevant_setting_change(Some("HIGHCONTRAST")));
    assert!(is_relevant_setting_change(Some("WindowsThemeElement")));
    assert!(is_relevant_setting_change(Some("UserPreferencesMask")));

    assert!(!is_relevant_setting_change(Some("Environment")));
    assert!(!is_relevant_setting_change(Some("intl")));
    assert!(!is_relevant_setting_change(Some("Policy")));
}

#[test]
fn theme_sync_bridge_deduplicates_and_fans_out_to_subscribers() {
    let bridge = Win32ThemeSyncBridge::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let last = Arc::new(Mutex::new(None::<Win32SystemThemeSnapshot>));

    let c_ref = Arc::clone(&calls);
    let l_ref = Arc::clone(&last);
    let sub_id = bridge.subscribe(Arc::new(move |snap| {
        c_ref.fetch_add(1, Ordering::SeqCst);
        *l_ref.lock().unwrap_or_else(PoisonError::into_inner) = Some(*snap);
    }));

    // Applying identical default snapshot is a no-op.
    assert!(!bridge.apply_snapshot(Win32SystemThemeSnapshot::default(), false));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let dark_snap = Win32SystemThemeSnapshot {
        variant: ThemeVariant::Dark,
        accent: Some(ThemeColor::rgb(0x00, 0x78, 0xD7)),
        transparency_enabled: false,
        animations_enabled: false,
        high_contrast: false,
    };
    assert!(bridge.apply_snapshot(dark_snap, false));
    assert_eq!(bridge.current_snapshot(), dark_snap);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(*last.lock().unwrap(), Some(dark_snap));

    // Duplicate apply is deduplicated.
    assert!(!bridge.apply_snapshot(dark_snap, false));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Unsubscribing stops further notifications.
    assert!(bridge.unsubscribe(sub_id));
    assert!(!bridge.unsubscribe(sub_id));
    let light_snap = Win32SystemThemeSnapshot { variant: ThemeVariant::Light, ..dark_snap };
    assert!(bridge.apply_snapshot(light_snap, false));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn apply_snapshot_to_toolkit_updates_theme_effects_and_motion_and_restores() {
    let _guard = crate::theme::global_theme_test_lock()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let initial_theme = crate::theme::current_theme();
    let initial_effects = crate::effects::current_effect_settings();
    let initial_motion = crate::motion::current_motion_settings();

    struct Restore {
        theme: crate::theme::Theme,
        effects: crate::effects::EffectSettings,
        motion: crate::motion::MotionSettings,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = crate::theme::set_theme(self.theme.clone());
            let _ = crate::effects::set_effect_settings(self.effects);
            let _ = crate::motion::set_motion_settings(self.motion);
        }
    }
    let _restore = Restore {
        theme: initial_theme,
        effects: initial_effects,
        motion: initial_motion,
    };

    // Start from a known baseline.
    let _ = crate::theme::set_theme(crate::theme::Theme::light());
    let _ = crate::effects::set_effect_settings(crate::effects::EffectSettings::default());
    let _ = crate::motion::set_motion_settings(crate::motion::MotionSettings::default());

    let accent = ThemeColor::rgb(0x1E, 0x90, 0xFF);
    let snap = Win32SystemThemeSnapshot {
        variant: ThemeVariant::Dark,
        accent: Some(accent),
        transparency_enabled: true,
        animations_enabled: false,
        high_contrast: true,
    };
    let outcome = apply_snapshot_to_toolkit(snap, Win32ThemeSyncPolicy::default());
    assert!(outcome.any_changed());
    assert!(outcome.theme_changed);
    assert!(outcome.effects_changed);
    assert!(outcome.motion_changed);

    let cur_theme = crate::theme::current_theme();
    assert_eq!(cur_theme.variant, ThemeVariant::Dark);
    assert_eq!(cur_theme.accent, AccentColor::new(accent));

    // High contrast disables glass/transparency/blur/frost even when transparency_enabled is true.
    let cur_effects = crate::effects::current_effect_settings();
    assert!(!cur_effects.transparency.enabled);
    assert!(!cur_effects.blur.enabled);
    assert!(!cur_effects.frost.enabled);

    // animations_enabled = false sets reduced_motion = true.
    let cur_motion = crate::motion::current_motion_settings();
    assert!(cur_motion.reduced_motion);

    // Turning off high contrast and re-enabling animations restores glass and motion.
    let snap2 = Win32SystemThemeSnapshot {
        variant: ThemeVariant::Light,
        accent: Some(ThemeColor::rgb(0x00, 0x66, 0xCC)),
        transparency_enabled: true,
        animations_enabled: true,
        high_contrast: false,
    };
    let outcome2 = apply_snapshot_to_toolkit(snap2, Win32ThemeSyncPolicy::default());
    assert!(outcome2.theme_changed && outcome2.effects_changed && outcome2.motion_changed);
    assert_eq!(crate::theme::current_theme().variant, ThemeVariant::Light);
    let eff2 = crate::effects::current_effect_settings();
    assert!(eff2.transparency.enabled && eff2.blur.enabled && eff2.frost.enabled);
    assert!(!crate::motion::current_motion_settings().reduced_motion);
}
