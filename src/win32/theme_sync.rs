//! Live Windows system appearance and accessibility theme synchronization.
//!
//! Reads Windows light/dark mode (`AppsUseLightTheme`), transparency (`EnableTransparency`),
//! DWM accent color (`AccentColor` / `WM_DWMCOLORIZATIONCOLORCHANGED`), animation preference
//! (`SPI_GETCLIENTAREAANIMATION`), and high-contrast state (`SPI_GETHIGHCONTRAST`), and
//! applies policy-filtered updates cleanly to HexTk's global `Theme`, `EffectSettings`,
//! and `MotionSettings`.
//!
//! All `unsafe` Win32 DLL calls (`advapi32.dll` / `user32.dll`) are isolated inside
//! `#[cfg(target_os = "windows")] mod native_theme`.

#![deny(unsafe_code)]
#![allow(dead_code)]

use crate::theme::{AccentColor, ThemeColor, ThemeVariant};
use std::sync::{Arc, Mutex, PoisonError};

/// Snapshot of Windows system theme, accent, transparency, motion, and high-contrast state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Win32SystemThemeSnapshot {
    pub variant: ThemeVariant,
    pub accent: Option<ThemeColor>,
    pub transparency_enabled: bool,
    pub animations_enabled: bool,
    pub high_contrast: bool,
}

impl Default for Win32SystemThemeSnapshot {
    fn default() -> Self {
        Self {
            variant: ThemeVariant::Light,
            accent: None,
            transparency_enabled: true,
            animations_enabled: true,
            high_contrast: false,
        }
    }
}

/// Policy controlling which Windows system appearance attributes propagate into HexTk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Win32ThemeSyncPolicy {
    pub sync_variant: bool,
    pub sync_accent: bool,
    pub sync_transparency: bool,
    pub sync_motion: bool,
    pub sync_high_contrast: bool,
}

impl Default for Win32ThemeSyncPolicy {
    fn default() -> Self {
        Self {
            sync_variant: true,
            sync_accent: true,
            sync_transparency: true,
            sync_motion: true,
            sync_high_contrast: true,
        }
    }
}

/// Summary of which HexTk global subsystems changed after applying a system snapshot.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Win32ThemeSyncOutcome {
    pub theme_changed: bool,
    pub effects_changed: bool,
    pub motion_changed: bool,
}

impl Win32ThemeSyncOutcome {
    pub(crate) const fn any_changed(self) -> bool {
        self.theme_changed || self.effects_changed || self.motion_changed
    }
}

/// Decodes Windows registry `DWM\AccentColor` (`0xAABBGGRR` ABGR) into an opaque [`ThemeColor`].
pub(crate) const fn decode_dwm_abgr_accent(abgr: u32) -> ThemeColor {
    let r = (abgr & 0xFF) as u8;
    let g = ((abgr >> 8) & 0xFF) as u8;
    let b = ((abgr >> 16) & 0xFF) as u8;
    ThemeColor::rgb(r, g, b)
}

/// Decodes `WM_DWMCOLORIZATIONCOLORCHANGED` `wparam` (`0xAARRGGBB` ARGB) into an opaque [`ThemeColor`].
pub(crate) const fn decode_dwm_argb_colorization(argb: u32) -> ThemeColor {
    let r = ((argb >> 16) & 0xFF) as u8;
    let g = ((argb >> 8) & 0xFF) as u8;
    let b = (argb & 0xFF) as u8;
    ThemeColor::rgb(r, g, b)
}

/// Returns `true` when a `WM_SETTINGCHANGE` `lparam` area string indicates an appearance
/// or accessibility setting change that warrants refreshing the system theme snapshot.
pub(crate) fn is_relevant_setting_change(area: Option<&str>) -> bool {
    let Some(raw) = area else {
        return true;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed.eq_ignore_ascii_case("ImmersiveColorSet")
        || trimmed.eq_ignore_ascii_case("VisualEffects")
        || trimmed.eq_ignore_ascii_case("HighContrast")
        || trimmed.eq_ignore_ascii_case("WindowsThemeElement")
        || trimmed.eq_ignore_ascii_case("UserPreferencesMask")
}

/// Applies `snapshot` into HexTk's global `Theme`, `EffectSettings`, and `MotionSettings`
/// according to `policy`.
pub(crate) fn apply_snapshot_to_toolkit(
    snapshot: Win32SystemThemeSnapshot,
    policy: Win32ThemeSyncPolicy,
) -> Win32ThemeSyncOutcome {
    let theme_changed = if policy.sync_variant || (policy.sync_accent && snapshot.accent.is_some()) {
        crate::theme::update_theme(|mut theme| {
            if policy.sync_variant && theme.variant != snapshot.variant {
                theme = theme.with_variant(snapshot.variant);
            }
            if policy.sync_accent
                && let Some(color) = snapshot.accent
            {
                theme = theme.with_accent(AccentColor::new(color));
            }
            theme
        })
    } else {
        false
    };

    let effects_changed = if policy.sync_transparency {
        let allow_glass =
            snapshot.transparency_enabled && !(policy.sync_high_contrast && snapshot.high_contrast);
        crate::effects::update_effect_settings(|mut s| {
            s.transparency.enabled = allow_glass;
            s.blur.enabled = allow_glass;
            s.frost.enabled = allow_glass;
            s
        })
    } else if policy.sync_high_contrast && snapshot.high_contrast {
        crate::effects::update_effect_settings(|mut s| {
            s.transparency.enabled = false;
            s.blur.enabled = false;
            s.frost.enabled = false;
            s
        })
    } else {
        false
    };

    let motion_changed = if policy.sync_motion {
        crate::motion::set_reduced_motion(!snapshot.animations_enabled)
    } else {
        false
    };

    Win32ThemeSyncOutcome { theme_changed, effects_changed, motion_changed }
}

type ThemeSyncSubscriber = Arc<dyn Fn(&Win32SystemThemeSnapshot) + Send + Sync>;

struct Win32ThemeSyncState {
    policy: Win32ThemeSyncPolicy,
    snapshot: Win32SystemThemeSnapshot,
    next_id: u64,
    subscribers: Vec<(u64, ThemeSyncSubscriber)>,
}

/// Thread-safe bridge coordinating Windows OS appearance notifications, deduplication,
/// HexTk global theme/effect/motion updates, and subscriber fan-out.
#[derive(Clone)]
pub(crate) struct Win32ThemeSyncBridge {
    inner: Arc<Mutex<Win32ThemeSyncState>>,
}

impl Default for Win32ThemeSyncBridge {
    fn default() -> Self {
        Self::new(Win32ThemeSyncPolicy::default())
    }
}

impl Win32ThemeSyncBridge {
    pub(crate) fn new(policy: Win32ThemeSyncPolicy) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Win32ThemeSyncState {
                policy,
                snapshot: Win32SystemThemeSnapshot::default(),
                next_id: 1,
                subscribers: Vec::new(),
            })),
        }
    }

    pub(crate) fn policy(&self) -> Win32ThemeSyncPolicy {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).policy
    }

    pub(crate) fn set_policy(&self, policy: Win32ThemeSyncPolicy) {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).policy = policy;
    }

    pub(crate) fn current_snapshot(&self) -> Win32SystemThemeSnapshot {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).snapshot
    }

    pub(crate) fn subscribe(&self, cb: ThemeSyncSubscriber) -> u64 {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let id = st.next_id;
        st.next_id = st.next_id.saturating_add(1).max(1);
        st.subscribers.push((id, cb));
        id
    }

    pub(crate) fn unsubscribe(&self, id: u64) -> bool {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let before = st.subscribers.len();
        st.subscribers.retain(|(existing, _)| *existing != id);
        st.subscribers.len() != before
    }

    /// Commits `next` if it differs from the cached snapshot, optionally pushes changes
    /// into HexTk's global theme/effects/motion stores, and notifies all subscribers.
    pub(crate) fn apply_snapshot(
        &self,
        next: Win32SystemThemeSnapshot,
        push_to_toolkit: bool,
    ) -> bool {
        let (policy, callbacks) = {
            let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if st.snapshot == next {
                return false;
            }
            st.snapshot = next;
            let cbs = st.subscribers.iter().map(|(_, cb)| Arc::clone(cb)).collect::<Vec<_>>();
            (st.policy, cbs)
        };

        if push_to_toolkit {
            let _ = apply_snapshot_to_toolkit(next, policy);
        }
        for cb in callbacks {
            cb(&next);
        }
        true
    }

    /// Queries the live Windows registry and `SystemParametersInfoW` settings, committing
    /// any delta. Always returns `false` on non-Windows targets.
    pub(crate) fn refresh_from_os(&self, push_to_toolkit: bool) -> bool {
        #[cfg(target_os = "windows")]
        {
            let snap = native_theme::read_system_snapshot();
            self.apply_snapshot(snap, push_to_toolkit)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = push_to_toolkit;
            false
        }
    }

    /// Handles `WM_SETTINGCHANGE` (`lparam` decoded as optional UTF-8 area string).
    pub(crate) fn on_setting_change(&self, area: Option<&str>) -> bool {
        if !is_relevant_setting_change(area) {
            return false;
        }
        self.refresh_from_os(true)
    }

    /// Handles `WM_DWMCOLORIZATIONCOLORCHANGED` (`wparam` = `0xAARRGGBB`).
    pub(crate) fn on_dwm_colorization_changed(&self, argb: u32) -> bool {
        let mut next = self.current_snapshot();
        next.accent = Some(decode_dwm_argb_colorization(argb));
        self.apply_snapshot(next, true)
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native_theme {
    use super::super::ffi::{
        Bool32, Dword, ERROR_SUCCESS, HKEY_CURRENT_USER, KEY_READ, Long, encode_wide,
    };
    use super::{
        Win32SystemThemeSnapshot, decode_dwm_abgr_accent, decode_dwm_argb_colorization,
    };
    use crate::theme::ThemeVariant;
    use libloading::Library;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;

    type Hkey = *mut c_void;

    const REG_DWORD: Dword = 4;
    const SPI_GETHIGHCONTRAST: u32 = 0x0042;
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;

    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        dw_flags: u32,
        lpsz_default_scheme: *mut u16,
    }

    struct Advapi32Reg {
        _lib: Library,
        reg_open_key_ex_w:
            unsafe extern "system" fn(Hkey, *const u16, Dword, Dword, *mut Hkey) -> Long,
        reg_query_value_ex_w: unsafe extern "system" fn(
            Hkey,
            *const u16,
            *mut Dword,
            *mut Dword,
            *mut u8,
            *mut Dword,
        ) -> Long,
        reg_close_key: unsafe extern "system" fn(Hkey) -> Long,
    }

    impl Advapi32Reg {
        fn load() -> Option<Self> {
            let lib = unsafe { Library::new("advapi32.dll") }.ok()?;
            unsafe {
                let reg_open_key_ex_w = *lib.get(b"RegOpenKeyExW\0").ok()?;
                let reg_query_value_ex_w = *lib.get(b"RegQueryValueExW\0").ok()?;
                let reg_close_key = *lib.get(b"RegCloseKey\0").ok()?;
                Some(Self { _lib: lib, reg_open_key_ex_w, reg_query_value_ex_w, reg_close_key })
            }
        }

        fn read_hkcu_dword(&self, subkey: &str, value_name: &str) -> Option<u32> {
            let subkey_w = encode_wide(subkey);
            let value_w = encode_wide(value_name);
            let mut key: Hkey = ptr::null_mut();
            let status = unsafe {
                (self.reg_open_key_ex_w)(
                    HKEY_CURRENT_USER as Hkey,
                    subkey_w.as_ptr(),
                    0,
                    KEY_READ,
                    &mut key,
                )
            };
            if status != ERROR_SUCCESS || key.is_null() {
                return None;
            }
            let mut reg_type: Dword = 0;
            let mut data: u32 = 0;
            let mut data_len: Dword = size_of::<u32>() as Dword;
            let qstatus = unsafe {
                (self.reg_query_value_ex_w)(
                    key,
                    value_w.as_ptr(),
                    ptr::null_mut(),
                    &mut reg_type,
                    (&mut data as *mut u32).cast::<u8>(),
                    &mut data_len,
                )
            };
            unsafe {
                let _ = (self.reg_close_key)(key);
            }
            if qstatus == ERROR_SUCCESS && reg_type == REG_DWORD && data_len == 4 {
                Some(data)
            } else {
                None
            }
        }
    }

    pub(crate) fn read_system_snapshot() -> Win32SystemThemeSnapshot {
        let mut snap = Win32SystemThemeSnapshot::default();

        if let Some(reg) = Advapi32Reg::load() {
            const PERSONALIZE_KEY: &str =
                r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
            const DWM_KEY: &str = r"Software\Microsoft\Windows\DWM";

            if let Some(apps_light) = reg.read_hkcu_dword(PERSONALIZE_KEY, "AppsUseLightTheme") {
                snap.variant = if apps_light == 0 { ThemeVariant::Dark } else { ThemeVariant::Light };
            }
            if let Some(trans) = reg.read_hkcu_dword(PERSONALIZE_KEY, "EnableTransparency") {
                snap.transparency_enabled = trans != 0;
            }
            if let Some(abgr) = reg.read_hkcu_dword(DWM_KEY, "AccentColor") {
                snap.accent = Some(decode_dwm_abgr_accent(abgr));
            } else if let Some(argb) = reg.read_hkcu_dword(DWM_KEY, "ColorizationColor") {
                snap.accent = Some(decode_dwm_argb_colorization(argb));
            }
        }

        if let Ok(user32) = unsafe { Library::new("user32.dll") }
            && let Ok(spi_sym) = unsafe {
                user32.get::<unsafe extern "system" fn(u32, u32, *mut c_void, u32) -> Bool32>(
                    b"SystemParametersInfoW\0",
                )
            }
        {
            let spi = *spi_sym;
            let mut anim: Bool32 = 1;
            if unsafe {
                spi(SPI_GETCLIENTAREAANIMATION, 0, (&mut anim as *mut Bool32).cast(), 0)
            } != 0
            {
                snap.animations_enabled = anim != 0;
            }

            let mut hc = HighContrastW {
                cb_size: size_of::<HighContrastW>() as u32,
                dw_flags: 0,
                lpsz_default_scheme: ptr::null_mut(),
            };
            if unsafe {
                spi(SPI_GETHIGHCONTRAST, hc.cb_size, (&mut hc as *mut HighContrastW).cast(), 0)
            } != 0
            {
                snap.high_contrast = (hc.dw_flags & HCF_HIGHCONTRASTON) != 0;
            }
        }

        snap
    }
}

#[cfg(test)]
mod tests {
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
}
