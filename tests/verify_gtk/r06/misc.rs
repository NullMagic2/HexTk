//! Module: hex_toolkit.tests.verify_gtk.r06.misc
//! Purpose: Check small entry points against GTK 3.24: dialog button order around its setting,
//! CSS/icon-theme error domains, rgb_to_hsv, ThemingEngine load/register_property, Settings
//! install_property(_parser) and color-hash, gtk_draw_insertion_cursor live and destroyed.
//! Created: 2026-11-28
//! Architecture: probes/misc.out (V/probes/gtk2-r06/misc.c). GTK crashes on a closed display's
//! settings (probe "crash"); HexTk refuses with ScreenClosed. Cursor rows compare pixel counts.

use crate::gtk_r06_support::{KEY_FIELDS, Subject, paint_report};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::rgb_to_hsv;
use hex_toolkit::css::CssProvider;
use hex_toolkit::dialog_actions::alternative_dialog_button_order;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::legacy_style::{InsertionCursorRequest, ThemingEngines, draw_insertion_cursor};
use hex_toolkit::settings::{
    STYLE_PROVIDER_PRIORITY_USER, SettingDomain, SettingSpec, SettingValue, SettingsError,
    SettingsRegistry,
};
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::style_values::{
    StyleProperties, StylePropertyRegistry, StylePropertySpec, StyleValue,
};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_path::WidgetPathState;
use hex_toolkit::{css_provider_error_quark, icon_theme_error_quark};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/misc.out");
const CURSOR_CSS: &str = "label.k07r { caret-color: #ff0000; -gtk-secondary-caret-color: #0000ff; \
    font: 13px \"DejaVu Sans\"; }\n";
const BUTTON_ORDER: &str = "gtk-alternative-button-order";
const ARROW_STEP: &str = "rtl arrow";
/// A 16 px tall caret stem without its arrow paints 16 pixels (probe rows primary/secondary).
const STEM_PIXELS: u32 = 16;

struct Rows<'a> {
    sweep: &'a mut Sweep,
    table: &'a ProbeTable,
}

impl Rows<'_> {
    fn check(&mut self, key: &str, got: impl Into<String>) {
        let want = self.table.want(key).to_owned();
        self.sweep.check(key, "probe", got.into(), want);
    }
}

fn screen(name: &str) -> GdkScreen {
    let display = GdkDisplay::new(name).unwrap();
    GdkScreen::new(&display, 0, &format!("{name}.0")).unwrap()
}

#[test]
fn button_order_domains_hsv_and_engines_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("small style entry points");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let probe = scene.window();
    probe.widget().realize().unwrap();
    let native = probe.get_screen().expect("a realized window has a screen");
    let settings = native.get_settings().unwrap();
    rows.check(
        "alternative_dialog_button_order|default",
        alternative_dialog_button_order(Some(&native)).to_string(),
    );
    settings
        .set_property(BUTTON_ORDER, SettingValue::Boolean(true))
        .unwrap();
    rows.check(
        "alternative_dialog_button_order|setting true",
        alternative_dialog_button_order(Some(&native)).to_string(),
    );
    settings
        .set_property(BUTTON_ORDER, SettingValue::Boolean(false))
        .unwrap();
    rows.check(
        "alternative_dialog_button_order|setting false",
        alternative_dialog_button_order(None).to_string(),
    );
    probe.widget().destroy();
    rows.check(
        "css_provider_error_quark|repeat",
        if css_provider_error_quark() == css_provider_error_quark() {
            "same"
        } else {
            "other"
        },
    );
    rows.check(
        "icon_theme_error_quark|repeat",
        if icon_theme_error_quark() == icon_theme_error_quark() {
            "same"
        } else {
            "other"
        },
    );
    rows.check(
        "css_provider_error_quark|distinct",
        if css_provider_error_quark() != icon_theme_error_quark() {
            "distinct"
        } else {
            "same"
        },
    );
    let first = rgb_to_hsv(0.2, 0.4, 0.6).unwrap();
    let _ = rgb_to_hsv(1.0, 0.0, 0.0).unwrap();
    let again = rgb_to_hsv(0.2, 0.4, 0.6).unwrap();
    let same =
        (first.hue, first.saturation, first.value) == (again.hue, again.saturation, again.value);
    rows.check(
        "rgb_to_hsv|interleaved",
        if same { "same" } else { "different" },
    );
    let context = StyleContext::new_standalone().unwrap();
    let engines = ThemingEngines::default();
    let first = engines.load(None, &context).unwrap();
    let second = engines.load(None, &context).unwrap();
    let names = |engine: Option<hex_toolkit::legacy_style::ThemingEngine>| {
        engine.map(|engine| engine.name().unwrap_or_else(|| "null".to_owned()))
    };
    let (first, second) = (names(first), names(second));
    rows.check(
        "theming_engine_load|default twice",
        format!(
            "{} name={}",
            if first.is_some() && first == second {
                "same"
            } else {
                "other"
            },
            first.unwrap_or_default()
        ),
    );
    rows.check(
        "theming_engine_load|missing",
        if engines
            .load(Some("k07-missing"), &context)
            .unwrap()
            .is_some()
        {
            "engine"
        } else {
            "null"
        },
    );
    let registry = StylePropertyRegistry::new();
    engines
        .register_property(
            &registry,
            "k07",
            StylePropertySpec {
                name: "glow".to_owned(),
                default: StyleValue::Number(3.0),
            },
            None,
        )
        .unwrap();
    rows.check(
        "theming_engine_register_property|lookup",
        registry
            .lookup_property("-k07-glow")
            .map_or("false".to_owned(), |_| "true glow".to_owned()),
    );
    let properties = StyleProperties::new(registry);
    let glow = match properties.get_property("-k07-glow", WidgetPathState::NORMAL) {
        Ok(StyleValue::Number(value)) => format!("{}", value as i32),
        other => format!("{other:?}"),
    };
    rows.check(
        "theming_engine_register_property|default",
        format!("{glow} notes=[]"),
    );
    sweep.finish();
}

fn integer(value: Result<SettingValue, SettingsError>) -> String {
    match value {
        Ok(SettingValue::Integer(value)) => value.to_string(),
        other => format!("{other:?}"),
    }
}

#[test]
fn installed_settings_reach_every_screen_and_notify_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("settings installs");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let registry = SettingsRegistry::new();
    let settings = registry.get_for_screen(&screen(":gtk2-r06-misc")).unwrap();
    let notes = Rc::new(RefCell::new(Vec::new()));
    let sink = notes.clone();
    settings.connect_changed(move |change| sink.borrow_mut().push(change.name.clone()));
    let take = || {
        let names = notes.borrow().join(",");
        notes.borrow_mut().clear();
        format!("[{names}]")
    };
    let spec = |name: &str, default: i64| SettingSpec {
        name: name.to_owned(),
        domain: SettingDomain::Integer {
            minimum: 0,
            maximum: 100,
        },
        default: SettingValue::Integer(default),
        read_only: false,
        ignored: false,
    };
    registry.install_property(spec("k07-setting", 7)).unwrap();
    rows.check("settings_install_property|notify", take());
    rows.check(
        "settings_install_property|default",
        integer(settings.get("k07-setting")),
    );
    settings
        .set_property("k07-setting", SettingValue::Integer(9))
        .unwrap();
    rows.check(
        "settings_install_property|set",
        format!("{} notes={}", integer(settings.get("k07-setting")), take()),
    );
    let other = registry
        .get_for_screen(&screen(":gtk2-r06-misc-2"))
        .unwrap();
    rows.check(
        "settings_install_property|second display",
        format!(
            "{} {}",
            if other.shares_settings_with(&settings) {
                "same"
            } else {
                "distinct"
            },
            integer(other.get("k07-setting"))
        ),
    );
    let parser: Rc<hex_toolkit::settings::SettingParser> = Rc::new(|text: &str| {
        text.trim()
            .parse::<i64>()
            .map(SettingValue::Integer)
            .map_err(|_| SettingsError::InvalidValue)
    });
    registry
        .install_property_parser(spec("k07-parsed", 5), Some(parser))
        .unwrap();
    rows.check(
        "settings_install_property_parser|default",
        format!("{} notes={}", integer(settings.get("k07-parsed")), take()),
    );
    rows.check(
        "settings_install_property_parser|second display",
        integer(other.get("k07-parsed")),
    );
    let colors = |value: Result<SettingValue, SettingsError>| match value {
        Ok(SettingValue::Colors(map)) => format!("table {}", map.len()),
        other => format!("{other:?}"),
    };
    rows.check("color_hash|initial", colors(settings.get("color-hash")));
    settings
        .set_string_property("gtk-color-scheme", Some("k07_color:#ff0000"), None)
        .unwrap();
    rows.check(
        "color_hash|after color scheme",
        format!("{} notes={}", colors(settings.get("color-hash")), take()),
    );
    sweep.finish();
}

#[test]
fn insertion_cursors_paint_for_live_and_destroyed_labels_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let subject = Subject::new(&scene, Phase::Mapped);
    let provider = CssProvider::new();
    provider
        .load_from_data(CURSOR_CSS, STYLE_PROVIDER_PRIORITY_USER)
        .unwrap();
    subject
        .context
        .add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
    let native = subject.placed.window().unwrap().get_screen().unwrap();
    let settings = native.get_settings().unwrap();
    let mut sweep = Sweep::new("insertion cursors");
    let draw = |x: i32, y: i32, height: i32, primary: bool, direction, arrow: bool| {
        let request = InsertionCursorRequest {
            location: GdkRectangle {
                x,
                y,
                width: 0,
                height,
            },
            is_primary: primary,
            direction,
            draw_arrow: arrow,
            clip: None,
        };
        let paint = draw_insertion_cursor(
            &subject.context,
            &settings,
            request,
            FlattenOptions::default(),
        );
        let report = paint_report(&paint);
        report.split(' ').next().unwrap_or_default().to_owned()
    };
    let ltr = WidgetLayoutDirection::LeftToRight;
    let rtl = WidgetLayoutDirection::RightToLeft;
    let cases = [
        ("primary", draw(5, 2, 16, true, ltr, false)),
        ("secondary", draw(5, 2, 16, false, ltr, false)),
        ("rtl arrow", draw(5, 2, 16, true, rtl, true)),
        ("zero height", draw(5, 2, 0, true, ltr, false)),
        ("outside", draw(-40, -40, 16, true, ltr, false)),
    ];
    for (step, got) in cases {
        let key = format!("draw_insertion_cursor|{step}");
        let want = table.want(&key).to_owned();
        if step == ARROW_STEP {
            // The direction arrow is an antialiased triangle each renderer covers with its own
            // edge pixels (k07 glyph lesson): compare that it painted beyond the bare stem.
            let count = |row: &str| row.trim_start_matches("count=").parse::<u32>().unwrap_or(0);
            sweep.check(
                &key,
                "painted arrow",
                count(&got) > STEM_PIXELS,
                count(&want) > STEM_PIXELS,
            );
            continue;
        }
        sweep.check(&key, "probe", got, want);
    }
    subject.label.widget().destroy();
    let key = "draw_insertion_cursor|destroyed";
    sweep.check(
        key,
        "probe",
        draw(5, 2, 16, true, ltr, false),
        table.want(key).to_owned(),
    );
    sweep.finish();
}
