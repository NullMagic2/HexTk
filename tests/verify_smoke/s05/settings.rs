//! Module: hex_toolkit.tests.verify_smoke.s05.settings
//! Purpose: Smoke GtkSettings: every GTK 3.24 setting default, typed setters, reset, custom
//! property installation and per-screen sharing.
//! Created: 2026-11-16
//! Architecture: Settings live in a private registry bound to an in-memory display identity, so
//! no settings.ini, XSETTINGS or user file is read or written; the default tables restate the
//! GTK 3.24 gtksettings.c defaults (enumerations as their integer values).

use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::settings::{
    SettingDomain, SettingSource, SettingSpec, SettingValue, Settings, SettingsError,
    SettingsRegistry,
};
use std::collections::BTreeMap;
use std::rc::Rc;

const DISPLAY_NAME: &str = ":smoke-s05";
const OTHER_DISPLAY_NAME: &str = ":smoke-s05-other";
const CUSTOM_SETTING: &str = "smoke-custom-limit";
const CUSTOM_DEFAULT: i64 = 3;
const CUSTOM_MAXIMUM: i64 = 9;
const ORIGIN: &str = "smoke-s05";
const CURSOR_ASPECT_RATIO: f32 = 0.04;
const BLINK_TIME: i64 = 800;

const BOOLEAN_DEFAULTS: [(&str, bool); 32] = [
    ("gtk-alternative-button-order", false),
    ("gtk-alternative-sort-arrows", false),
    ("gtk-application-prefer-dark-theme", false),
    ("gtk-auto-mnemonics", true),
    ("gtk-button-images", false),
    ("gtk-can-change-accels", false),
    ("gtk-cursor-blink", true),
    ("gtk-dialogs-use-header", false),
    ("gtk-enable-accels", true),
    ("gtk-enable-animations", true),
    ("gtk-enable-event-sounds", true),
    ("gtk-enable-input-feedback-sounds", true),
    ("gtk-enable-mnemonics", true),
    ("gtk-enable-primary-paste", true),
    ("gtk-enable-tooltips", true),
    ("gtk-entry-select-on-focus", true),
    ("gtk-error-bell", true),
    ("gtk-keynav-cursor-only", false),
    ("gtk-keynav-use-caret", false),
    ("gtk-keynav-wrap-around", true),
    ("gtk-label-select-on-focus", true),
    ("gtk-menu-images", false),
    ("gtk-overlay-scrolling", true),
    ("gtk-primary-button-warps-slider", true),
    ("gtk-recent-files-enabled", true),
    ("gtk-shell-shows-app-menu", false),
    ("gtk-shell-shows-desktop", true),
    ("gtk-shell-shows-menubar", false),
    ("gtk-show-input-method-menu", false),
    ("gtk-show-unicode-menu", false),
    ("gtk-split-cursor", true),
    ("gtk-touchscreen-mode", false),
];

const INTEGER_DEFAULTS: [(&str, i64); 29] = [
    ("gtk-cursor-blink-time", 1200),
    ("gtk-cursor-blink-timeout", 10),
    ("gtk-cursor-theme-size", 0),
    ("gtk-dnd-drag-threshold", 8),
    ("gtk-double-click-distance", 5),
    ("gtk-double-click-time", 400),
    ("gtk-entry-password-hint-timeout", 0),
    ("gtk-fontconfig-timestamp", 0),
    ("gtk-im-preedit-style", 1),
    ("gtk-im-status-style", 1),
    ("gtk-long-press-time", 500),
    ("gtk-menu-bar-popup-delay", 0),
    ("gtk-menu-popdown-delay", 1000),
    ("gtk-menu-popup-delay", 225),
    ("gtk-recent-files-limit", 50),
    ("gtk-recent-files-max-age", 30),
    ("gtk-scrolled-window-placement", 0),
    ("gtk-timeout-expand", 500),
    ("gtk-timeout-initial", 500),
    ("gtk-timeout-repeat", 50),
    ("gtk-toolbar-icon-size", 3),
    ("gtk-toolbar-style", 3),
    ("gtk-tooltip-browse-mode-timeout", 500),
    ("gtk-tooltip-browse-timeout", 60),
    ("gtk-tooltip-timeout", 500),
    ("gtk-visible-focus", 1),
    ("gtk-xft-antialias", -1),
    ("gtk-xft-dpi", -1),
    ("gtk-xft-hinting", -1),
];

const TEXT_DEFAULTS: [(&str, Option<&str>); 22] = [
    (
        "gtk-color-palette",
        Some(
            "black:white:gray50:red:purple:blue:light blue:green:yellow:orange:lavender:brown:\
             goldenrod4:dodger blue:pink:light green:gray10:gray30:gray75:gray90",
        ),
    ),
    ("gtk-color-scheme", Some("")),
    ("gtk-cursor-theme-name", None),
    (
        "gtk-decoration-layout",
        Some("menu:minimize,maximize,close"),
    ),
    ("gtk-fallback-icon-theme", None),
    ("gtk-file-chooser-backend", None),
    ("gtk-font-name", Some("Sans 10")),
    ("gtk-icon-sizes", None),
    ("gtk-icon-theme-name", Some("Adwaita")),
    ("gtk-im-module", None),
    ("gtk-key-theme-name", None),
    ("gtk-menu-bar-accel", Some("F10")),
    ("gtk-modules", None),
    ("gtk-print-backends", Some("file,cups")),
    (
        "gtk-print-preview-command",
        Some("evince --unlink-tempfile --preview --print-settings %s %f"),
    ),
    ("gtk-sound-theme-name", Some("freedesktop")),
    ("gtk-theme-name", Some("Adwaita")),
    ("gtk-titlebar-double-click", Some("toggle-maximize")),
    ("gtk-titlebar-middle-click", Some("none")),
    ("gtk-titlebar-right-click", Some("menu")),
    ("gtk-xft-hintstyle", None),
    ("gtk-xft-rgba", None),
];

fn screen(name: &str) -> GdkScreen {
    let display = GdkDisplay::new(name).unwrap();
    GdkScreen::new(&display, 0, &format!("{name}.0")).unwrap()
}

fn settings() -> (SettingsRegistry, Settings) {
    let registry = SettingsRegistry::new();
    let settings = registry.get_for_screen(&screen(DISPLAY_NAME)).unwrap();
    (registry, settings)
}

fn settings_on(screen: &GdkScreen) -> (SettingsRegistry, Settings) {
    let registry = SettingsRegistry::new();
    let settings = registry.get_for_screen(screen).unwrap();
    (registry, settings)
}

fn change_log(settings: &Settings) -> Rc<std::cell::RefCell<Vec<String>>> {
    let log = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = log.clone();
    settings.connect_changed(move |change| sink.borrow_mut().push(change.name.clone()));
    log
}

#[test]
fn settings_defaults_match_gtk() {
    let (registry, settings) = settings();
    for (name, default) in BOOLEAN_DEFAULTS {
        assert_eq!(
            settings.get(name),
            Ok(SettingValue::Boolean(default)),
            "{name}"
        );
    }
    for (name, default) in INTEGER_DEFAULTS {
        assert_eq!(
            settings.get(name),
            Ok(SettingValue::Integer(default)),
            "{name}"
        );
    }
    for (name, default) in TEXT_DEFAULTS {
        let expected = SettingValue::Text(default.map(str::to_owned));
        assert_eq!(settings.get(name), Ok(expected), "{name}");
    }
    match settings.get("gtk-cursor-aspect-ratio").unwrap() {
        SettingValue::Double(value) => assert_eq!(value as f32, CURSOR_ASPECT_RATIO),
        SettingValue::Float(value) => assert_eq!(value, CURSOR_ASPECT_RATIO),
        other => panic!("cursor aspect ratio is a float, got {other:?}"),
    }
    assert_eq!(
        settings.get("color-hash"),
        Ok(SettingValue::Colors(BTreeMap::new()))
    );
    let source = settings.observation("gtk-theme-name").unwrap().source;
    assert_eq!(source, SettingSource::Default);
    assert_eq!(
        settings.get("gtk-missing"),
        Err(SettingsError::UnknownProperty)
    );
    assert!(registry.list_properties().len() > INTEGER_DEFAULTS.len());
}

#[test]
fn settings_typed_setters_reset_and_screens() {
    let primary = screen(DISPLAY_NAME);
    let (registry, settings) = settings_on(&primary);
    assert!(
        registry.get_default().unwrap().is_none(),
        "no default screen yet"
    );
    registry.set_default_screen(Some(&primary)).unwrap();
    let default = registry.get_default().unwrap().expect("default settings");
    assert!(
        default.shares_settings_with(&settings),
        "one Settings per display"
    );
    let again = registry.get_for_screen(&primary).unwrap();
    assert!(again.shares_settings_with(&settings));
    let other = registry
        .get_for_screen(&screen(OTHER_DISPLAY_NAME))
        .unwrap();
    assert!(
        !other.shares_settings_with(&settings),
        "each display has its own"
    );

    let log = change_log(&settings);
    settings
        .set_property("gtk-cursor-blink", SettingValue::Boolean(false))
        .unwrap();
    assert_eq!(
        settings.get("gtk-cursor-blink"),
        Ok(SettingValue::Boolean(false))
    );
    assert_eq!(
        settings.get("gtk-cursor-blink").ok(),
        Some(SettingValue::Boolean(false))
    );
    assert_eq!(
        other.get("gtk-cursor-blink"),
        Ok(SettingValue::Boolean(true)),
        "another display keeps its own value"
    );
    settings
        .set_long_property("gtk-cursor-blink-time", BLINK_TIME, Some(ORIGIN))
        .unwrap();
    assert_eq!(
        settings.get("gtk-cursor-blink-time"),
        Ok(SettingValue::Integer(BLINK_TIME))
    );
    settings
        .set_double_property("gtk-cursor-aspect-ratio", 0.1, Some(ORIGIN))
        .unwrap();
    assert!(matches!(
        settings.get("gtk-cursor-aspect-ratio").unwrap(),
        SettingValue::Double(value) if (value - 0.1).abs() < 1e-6
    ));
    settings
        .set_string_property("gtk-theme-name", Some("Smoke"), Some(ORIGIN))
        .unwrap();
    assert_eq!(
        settings.get("gtk-theme-name"),
        Ok(SettingValue::Text(Some("Smoke".to_owned())))
    );
    settings
        .set_property_value(
            "gtk-font-name",
            SettingValue::Text(Some("Serif 12".to_owned())),
            None,
        )
        .unwrap();
    assert_eq!(
        settings.get("gtk-font-name"),
        Ok(SettingValue::Text(Some("Serif 12".to_owned())))
    );
    for name in [
        "gtk-cursor-blink",
        "gtk-cursor-blink-time",
        "gtk-theme-name",
        "gtk-font-name",
    ] {
        assert!(
            log.borrow().iter().any(|seen| seen == name),
            "{name} notifies"
        );
    }

    assert_eq!(
        settings.set_property("color-hash", SettingValue::Colors(BTreeMap::new())),
        Err(SettingsError::ReadOnly)
    );
    assert_eq!(
        settings.set_property("gtk-missing", SettingValue::Boolean(true)),
        Err(SettingsError::UnknownProperty)
    );
    assert!(
        settings
            .set_property("gtk-dnd-drag-threshold", SettingValue::Integer(0))
            .is_err(),
        "the drag threshold minimum is one"
    );
    assert!(
        settings
            .set_string_property("gtk-theme-name", None, None)
            .is_err()
    );

    settings.reset_property("gtk-cursor-blink").unwrap();
    assert_eq!(
        settings.get("gtk-cursor-blink"),
        Ok(SettingValue::Boolean(true)),
        "reset restores the default"
    );
    assert_eq!(
        settings.reset_property("gtk-missing"),
        Err(SettingsError::UnknownProperty)
    );
}

#[test]
fn settings_install_custom_properties() {
    let (registry, settings) = settings();
    let log = change_log(&settings);
    let spec = SettingSpec {
        name: CUSTOM_SETTING.to_owned(),
        domain: SettingDomain::Integer {
            minimum: 0,
            maximum: CUSTOM_MAXIMUM,
        },
        default: SettingValue::Integer(CUSTOM_DEFAULT),
        read_only: false,
        ignored: false,
    };
    registry.install_property(spec.clone()).unwrap();
    assert_eq!(
        settings.get(CUSTOM_SETTING),
        Ok(SettingValue::Integer(CUSTOM_DEFAULT))
    );
    assert_eq!(
        log.borrow()
            .iter()
            .filter(|name| *name == CUSTOM_SETTING)
            .count(),
        1,
        "installing notifies existing settings once"
    );
    assert_eq!(
        registry.install_property(spec.clone()),
        Err(SettingsError::Duplicate)
    );
    let invalid = SettingSpec {
        name: "1-starts-with-digit".to_owned(),
        ..spec.clone()
    };
    assert_eq!(
        registry.install_property(invalid),
        Err(SettingsError::InvalidName)
    );
    settings
        .set_property(CUSTOM_SETTING, SettingValue::Integer(CUSTOM_MAXIMUM))
        .unwrap();
    assert!(
        settings
            .set_property(CUSTOM_SETTING, SettingValue::Integer(CUSTOM_MAXIMUM + 1))
            .is_err()
    );

    let parsed = SettingSpec {
        name: "smoke-parsed-flag".to_owned(),
        domain: SettingDomain::Boolean,
        default: SettingValue::Boolean(false),
        read_only: false,
        ignored: false,
    };
    let parser: Rc<hex_toolkit::settings::SettingParser> =
        Rc::new(|text: &str| Ok(SettingValue::Boolean(text == "on")));
    registry
        .install_property_parser(parsed, Some(parser))
        .unwrap();
    settings
        .parse_and_set("smoke-parsed-flag", "on", SettingSource::Application, None)
        .unwrap();
    assert_eq!(
        settings.get("smoke-parsed-flag"),
        Ok(SettingValue::Boolean(true))
    );
}
