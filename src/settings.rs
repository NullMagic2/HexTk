//! Display settings registry, layered sources, settings.ini loading, and theme/icon/IM bindings.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::GdkScreen;
use crate::signal::{HandlerId, Signal};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(crate) const ALTERNATIVE_BUTTON_ORDER_SETTING: &str = "gtk-alternative-button-order";
pub(crate) const XFT_ANTIALIAS_SETTING: &str = "gtk-xft-antialias";
pub(crate) const XFT_HINTING_SETTING: &str = "gtk-xft-hinting";
pub(crate) const XFT_HINTSTYLE_SETTING: &str = "gtk-xft-hintstyle";
pub(crate) const XFT_RGBA_SETTING: &str = "gtk-xft-rgba";
pub(crate) const XFT_FONT_OPTIONS_SETTINGS: [&str; 4] = [
    XFT_ANTIALIAS_SETTING, XFT_HINTING_SETTING, XFT_HINTSTYLE_SETTING, XFT_RGBA_SETTING,
];
pub(crate) const CURSOR_ASPECT_RATIO_SETTING: &str = "gtk-cursor-aspect-ratio";
pub(crate) const SPLIT_CURSOR_SETTING: &str = "gtk-split-cursor";
pub(crate) const DEFAULT_CURSOR_ASPECT_RATIO: f32 = 0.04;
pub const DEFAULT_DOUBLE_CLICK_MILLISECONDS: u32 = 400;
pub(crate) const DEFAULT_DOUBLE_CLICK_DISTANCE: u32 = 5;
pub(crate) const DEFAULT_LONG_PRESS_MILLISECONDS: u32 = 500;
pub(crate) const PRIMARY_BUTTON_WARPS_SLIDER_SETTING: &str = "gtk-primary-button-warps-slider";
pub(crate) const DEFAULT_PRIMARY_BUTTON_WARPS_SLIDER: bool = true;
pub(crate) const ENABLE_PRIMARY_PASTE_SETTING: &str = "gtk-enable-primary-paste";
pub(crate) const DEFAULT_ENABLE_PRIMARY_PASTE: bool = true;
pub(crate) const ERROR_BELL_SETTING: &str = "gtk-error-bell";
pub(crate) const DEFAULT_ERROR_BELL: bool = true;
pub(crate) const OVERLAY_SCROLLING_SETTING: &str = "gtk-overlay-scrolling";
pub(crate) const DEFAULT_OVERLAY_SCROLLING: bool = true;
pub(crate) const THEME_NAME_SETTING: &str = "gtk-theme-name";
pub(crate) const PREFER_DARK_THEME_SETTING: &str = "gtk-application-prefer-dark-theme";
pub(crate) const KEY_THEME_NAME_SETTING: &str = "gtk-key-theme-name";
pub(crate) const ICON_THEME_NAME_SETTING: &str = "gtk-icon-theme-name";
pub(crate) const IM_MODULE_SETTING: &str = "gtk-im-module";
pub(crate) const MODULES_SETTING: &str = "gtk-modules";
pub(crate) const FONTCONFIG_TIMESTAMP_SETTING: &str = "gtk-fontconfig-timestamp";
pub(crate) const PRINT_BACKENDS_SETTING: &str = "gtk-print-backends";
pub(crate) const PRINT_PREVIEW_COMMAND_SETTING: &str = "gtk-print-preview-command";
pub(crate) const DEFAULT_THEME_NAME: &str = "Adwaita";
pub(crate) const DEFAULT_ICON_THEME_NAME: &str = "Adwaita";
pub const DEFAULT_PRINT_BACKENDS: &str = "file,cups";
pub const DEFAULT_PRINT_PREVIEW_COMMAND: &str = "evince --unlink-tempfile --preview --print-settings %s %f";
pub(crate) const STYLE_PROVIDER_PRIORITY_THEME: u32 = 200;
pub(crate) const STYLE_PROVIDER_PRIORITY_USER: u32 = 800;
pub(crate) const DEFAULT_LEGACY_COLOR_PALETTE: &str = "black:white:gray50:red:purple:blue:light blue:green:yellow:orange:lavender:brown:goldenrod4:dodger blue:pink:light green:gray10:gray30:gray75:gray90";
pub(crate) const DEFAULT_DND_DRAG_THRESHOLD: i64 = 8;

const SETTINGS_I64_UPPER_EXCLUSIVE: f64 = 9_223_372_036_854_775_808.0;
const SETTINGS_U64_UPPER_EXCLUSIVE: f64 = 18_446_744_073_709_551_616.0;
const I32_MAX: i64 = i32::MAX as i64;

fn set_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Settings, kind, msg)
}
fn invalid_val() -> ToolkitError { set_err(ErrorKind::InvalidArgument, "settings: invalid value") }
fn screen_closed() -> ToolkitError { set_err(ErrorKind::Unavailable, "settings: screen closed") }
fn invalid<E>(_: E) -> ToolkitError { invalid_val() }
fn valid_text(text: &str) -> bool { !text.contains('\0') }

#[derive(Clone)]
pub struct SettingBoxedValue {
    type_id: std::any::TypeId,
    value: Option<Rc<dyn std::any::Any>>,
}

impl SettingBoxedValue {
    pub fn new<T: std::any::Any>(value: T) -> Self { Self::from_rc(Rc::new(value)) }
    pub fn from_rc<T: std::any::Any>(value: Rc<T>) -> Self { Self { type_id: std::any::TypeId::of::<T>(), value: Some(value) } }
    pub fn null<T: std::any::Any>() -> Self { Self { type_id: std::any::TypeId::of::<T>(), value: None } }
    pub(crate) fn type_id(&self) -> std::any::TypeId { self.type_id }
    pub fn downcast<T: std::any::Any>(&self) -> Option<Rc<T>> { self.value.as_ref()?.clone().downcast::<T>().ok() }
    pub fn is_null(&self) -> bool { self.value.is_none() }
}

impl std::fmt::Debug for SettingBoxedValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingBoxedValue").field("type_id", &self.type_id).field("is_null", &self.is_null()).finish()
    }
}

impl PartialEq for SettingBoxedValue {
    fn eq(&self, other: &Self) -> bool {
        self.type_id == other.type_id && match (&self.value, &other.value) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}
impl Eq for SettingBoxedValue {}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Boolean(bool),
    Integer(i64),
    Unsigned(u64),
    Boxed(SettingBoxedValue),
    Float(f32),
    Double(f64),
    Expression(Option<String>),
    Text(Option<String>),
    Colors(BTreeMap<String, crate::gdk_values::GdkColor>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SettingIntegerWidth { #[allow(dead_code)] Byte, Int32, Long64 }

impl SettingIntegerWidth {
    fn signed_bounds(self) -> (i64, i64) {
        match self { Self::Byte => (i64::from(i8::MIN), i64::from(i8::MAX)), Self::Int32 => (i64::from(i32::MIN), I32_MAX), Self::Long64 => (i64::MIN, i64::MAX) }
    }
    fn unsigned_maximum(self) -> u64 {
        match self { Self::Byte => u64::from(u8::MAX), Self::Int32 => u64::from(u32::MAX), Self::Long64 => u64::MAX }
    }
    fn cast_signed(self, v: i64) -> i64 {
        match self { Self::Byte => i64::from(v as i8), Self::Int32 => i64::from(v as i32), Self::Long64 => v }
    }
    pub(crate) fn cast_unsigned(self, v: i64) -> u64 {
        match self { Self::Byte => u64::from(v as u8), Self::Int32 => u64::from(v as u32), Self::Long64 => v as u64 }
    }
    pub(crate) fn unsigned_value(self, v: u64) -> SettingValue {
        match self { Self::Byte | Self::Int32 => SettingValue::Integer(v as i64), Self::Long64 => SettingValue::Unsigned(v) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SettingDomain {
    Boolean,
    #[allow(dead_code)] Integer { minimum: i64, maximum: i64 },
    SignedInteger { width: SettingIntegerWidth, minimum: i64, maximum: i64 },
    UnsignedInteger { width: SettingIntegerWidth, minimum: u64, maximum: u64 },
    Enumeration(Vec<crate::style_values::RcEnumValue>),
    #[allow(dead_code)] Flags(Vec<crate::style_values::RcFlagsValue>),
    #[allow(dead_code)] Boxed(std::any::TypeId),
    #[allow(dead_code)] Double { minimum: f64, maximum: f64 },
    Float { minimum: f32, maximum: f32 },
    Text,
    Colors,
}

impl SettingDomain {
    fn accepts(&self, value: &SettingValue) -> bool {
        match (self, value) {
            (Self::Boolean, SettingValue::Boolean(_)) => true,
            (Self::Integer { minimum, maximum }, SettingValue::Integer(v)) => v >= minimum && v <= maximum,
            (Self::SignedInteger { width, minimum, maximum }, SettingValue::Integer(v)) => {
                let (lo, hi) = width.signed_bounds();
                v >= minimum && v <= maximum && *v >= lo && *v <= hi
            }
            (Self::UnsignedInteger { width, minimum, maximum }, v) => {
                let u = match v {
                    SettingValue::Integer(v) if *width != SettingIntegerWidth::Long64 && *v >= 0 => Some(*v as u64),
                    SettingValue::Unsigned(v) if *width == SettingIntegerWidth::Long64 => Some(*v),
                    _ => None,
                };
                u.is_some_and(|v| v >= *minimum && v <= *maximum && v <= width.unsigned_maximum())
            }
            (Self::Enumeration(vals), SettingValue::Integer(v)) => i32::try_from(*v).is_ok_and(|v| vals.iter().any(|e| e.value == v)),
            (Self::Flags(vals), SettingValue::Integer(v)) => u32::try_from(*v).is_ok_and(|v| v & !vals.iter().fold(0, |b, e| b | e.value) == 0),
            (Self::Boxed(exp), SettingValue::Boxed(v)) => *exp == v.type_id(),
            (Self::Double { minimum, maximum }, SettingValue::Double(v)) => v.is_finite() && v >= minimum && v <= maximum,
            (Self::Float { minimum, maximum }, SettingValue::Double(v)) => v.is_finite() && *v >= f64::from(*minimum) && *v <= f64::from(*maximum),
            (Self::Text, SettingValue::Text(v)) => v.as_deref().is_none_or(valid_text),
            (Self::Colors, SettingValue::Colors(vals)) => vals.keys().all(|n| valid_text(n)),
            _ => false,
        }
    }

    fn coerce(&self, value: SettingValue) -> Result<SettingValue, ToolkitError> {
        let value = match (self, value) {
            (Self::Double { .. } | Self::Float { .. }, SettingValue::Float(v)) => SettingValue::Double(f64::from(v)),
            (Self::Float { .. }, SettingValue::Double(v)) => SettingValue::Double(f64::from(v as f32)),
            (Self::UnsignedInteger { width, .. }, SettingValue::Unsigned(v)) if v <= width.unsigned_maximum() => width.unsigned_value(v),
            (Self::UnsignedInteger { width: SettingIntegerWidth::Long64, .. }, SettingValue::Integer(v)) if v >= 0 => SettingValue::Unsigned(v as u64),
            (_, v) => v,
        };
        self.accepts(&value).then_some(value).ok_or_else(invalid_val)
    }

    fn validate(&self) -> Result<(), ToolkitError> {
        let named = |n: &str, nick: &str| !n.is_empty() && valid_text(n) && valid_text(nick);
        let ok = match self {
            Self::Float { minimum, maximum } => minimum.is_finite() && maximum.is_finite(),
            Self::Double { minimum, maximum } => minimum.is_finite() && maximum.is_finite(),
            Self::SignedInteger { width, minimum, maximum } => {
                let (lo, hi) = width.signed_bounds();
                minimum <= maximum && *minimum >= lo && *maximum <= hi
            }
            Self::UnsignedInteger { width, minimum, maximum } => minimum <= maximum && *maximum <= width.unsigned_maximum(),
            Self::Enumeration(vals) => !vals.is_empty() && vals.iter().all(|v| named(&v.name, &v.nickname)),
            Self::Flags(vals) => vals.iter().all(|v| named(&v.name, &v.nickname)),
            _ => true,
        };
        ok.then_some(()).ok_or_else(invalid_val)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SettingSpec {
    pub name: String,
    pub domain: SettingDomain,
    pub default: SettingValue,
    pub read_only: bool,
    pub ignored: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum SettingSource { Default, Theme, Session, Application }

#[derive(Clone, Debug, PartialEq)]
pub struct SettingObservation {
    pub value: SettingValue,
    pub source: SettingSource,
    pub origin: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingNotification {
    pub name: String,
    pub previous: SettingObservation,
    pub current: SettingObservation,
}

pub(crate) type SettingParser = dyn Fn(&str) -> Result<SettingValue, ToolkitError>;
struct SettingSchema { spec: SettingSpec, parser: Option<Rc<SettingParser>> }

struct RegistryInner {
    schemas: RefCell<BTreeMap<String, Rc<SettingSchema>>>,
    screens: RefCell<Vec<(GdkScreen, Rc<SettingsInner>)>>,
    default: RefCell<Option<GdkScreen>>,
    numeric_decimal_separator: RefCell<Rc<str>>,
}

#[derive(Clone)]
pub struct SettingsRegistry(Rc<RegistryInner>);
impl Default for SettingsRegistry { fn default() -> Self { Self::new() } }

struct SettingsInner {
    screen: GdkScreen,
    values: RefCell<BTreeMap<String, BTreeMap<SettingSource, SettingObservation>>>,
    notify: Signal<SettingNotification>,
    queued: RefCell<BTreeMap<String, QueuedSetting>>,
    active_notifications: RefCell<BTreeMap<String, Rc<Cell<bool>>>>,
}

#[derive(Clone)]
pub struct Settings(Rc<SettingsInner>, SettingsRegistry);

impl SettingsRegistry {
    pub fn new() -> Self {
        let registry = Self(Rc::new(RegistryInner {
            schemas: RefCell::new(BTreeMap::new()), screens: RefCell::new(Vec::new()),
            default: RefCell::new(None), numeric_decimal_separator: RefCell::new(Rc::from(".")),
        }));
        for spec in builtin_specs() {
            let parser = settings_domain_parser(&spec.domain);
            registry.install_schema(spec, parser).expect("valid builtin setting schema");
        }
        registry
    }

    pub(crate) fn numeric_decimal_separator(&self) -> Rc<str> { self.0.numeric_decimal_separator.borrow().clone() }

    pub(crate) fn set_default_screen(&self, screen: Option<&GdkScreen>) -> Result<(), ToolkitError> {
        if screen.is_some_and(|s| s.display().is_closed()) { return Err(screen_closed()); }
        self.0.default.replace(screen.cloned());
        Ok(())
    }

    pub fn get_default(&self) -> Result<Option<Settings>, ToolkitError> {
        self.0.default.borrow().clone().map(|s| self.get_for_screen(&s)).transpose()
    }

    pub fn get_for_screen(&self, screen: &GdkScreen) -> Result<Settings, ToolkitError> {
        if screen.display().is_closed() { return Err(screen_closed()); }
        let mut screens = self.0.screens.borrow_mut();
        if let Some((_, inner)) = screens.iter().find(|(c, _)| c.display() == screen.display()) {
            return Ok(Settings(inner.clone(), self.clone()));
        }
        let inner = Rc::new(SettingsInner {
            screen: screen.clone(), values: RefCell::new(BTreeMap::new()), notify: Signal::new(),
            queued: RefCell::new(BTreeMap::new()), active_notifications: RefCell::new(BTreeMap::new()),
        });
        screens.push((screen.clone(), inner.clone()));
        Ok(Settings(inner, self.clone()))
    }

    fn install_schema(&self, mut spec: SettingSpec, parser: Option<Rc<SettingParser>>) -> Result<(), ToolkitError> {
        if !spec.name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
            return Err(set_err(ErrorKind::InvalidText, "settings: invalid name"));
        }
        spec.name = spec.name.replace('_', "-");
        if spec.name.is_empty() || !spec.name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(set_err(ErrorKind::InvalidText, "settings: invalid name"));
        }
        spec.domain.validate()?;
        let needs_parser = match &spec.domain {
            SettingDomain::Flags(_) | SettingDomain::Boxed(_) => true,
            SettingDomain::Colors => spec.name != "color-hash",
            _ => false,
        };
        if needs_parser && parser.is_none() { return Err(set_err(ErrorKind::InvalidText, "settings: parser required")); }
        spec.default = spec.domain.coerce(spec.default)?;
        if self.0.schemas.borrow().contains_key(&spec.name) { return Err(set_err(ErrorKind::AlreadyAttached, "settings: duplicate")); }
        let name = spec.name.clone();
        self.0.schemas.borrow_mut().insert(name.clone(), Rc::new(SettingSchema { spec, parser }));
        let settings: Vec<_> = self.0.screens.borrow().iter().map(|(_, i)| Settings(i.clone(), self.clone())).collect();
        for inst in settings {
            let previous = inst.observation(&name)?;
            if inst.0.queued.borrow().contains_key(&name) { let _ = inst.apply_queued_property(&name, false); }
            let current = inst.observation(&name)?;
            inst.notify(SettingNotification { name: name.clone(), previous, current });
        }
        Ok(())
    }

    pub(crate) fn list_properties(&self) -> Vec<SettingSpec> {
        self.0.schemas.borrow().values().map(|s| s.spec.clone()).collect()
    }

    fn schema(&self, name: &str) -> Result<Rc<SettingSchema>, ToolkitError> {
        self.0.schemas.borrow().get(name).cloned().ok_or_else(|| set_err(ErrorKind::NotFound, "settings: unknown property"))
    }
}

impl Settings {
    pub(crate) fn font_options(&self) -> Result<crate::gdk_desktop::GdkFontOptions, ToolkitError> {
        use crate::gdk_desktop::{GdkFontAntialias, GdkFontHintMetrics, GdkFontHintStyle, GdkFontOptions, GdkFontSubpixelOrder};
        let integer = |n| match self.get(n)? { SettingValue::Integer(v) => Ok(v), _ => Err(invalid_val()) };
        let text = |n| match self.get(n)? { SettingValue::Text(v) => Ok(v), _ => Err(invalid_val()) };
        let (aa, hint, style, rgba) = (integer(XFT_ANTIALIAS_SETTING)?, integer(XFT_HINTING_SETTING)?, text(XFT_HINTSTYLE_SETTING)?, text(XFT_RGBA_SETTING)?);
        let hint_style = match hint {
            0 => GdkFontHintStyle::None,
            1 => match style.as_deref() {
                Some("hintnone") => GdkFontHintStyle::None,
                Some("hintslight") => GdkFontHintStyle::Slight,
                Some("hintmedium") => GdkFontHintStyle::Medium,
                Some("hintfull") => GdkFontHintStyle::Full,
                _ => GdkFontHintStyle::Default,
            },
            _ => GdkFontHintStyle::Default,
        };
        let subpixel_order = match rgba.as_deref() {
            Some("rgb") => GdkFontSubpixelOrder::Rgb,
            Some("bgr") => GdkFontSubpixelOrder::Bgr,
            Some("vrgb") => GdkFontSubpixelOrder::Vrgb,
            Some("vbgr") => GdkFontSubpixelOrder::Vbgr,
            _ => GdkFontSubpixelOrder::Default,
        };
        let antialias = match aa {
            0 => GdkFontAntialias::None,
            1 if subpixel_order != GdkFontSubpixelOrder::Default => GdkFontAntialias::Subpixel,
            1 => GdkFontAntialias::Gray,
            _ => GdkFontAntialias::Default,
        };
        Ok(GdkFontOptions { antialias, subpixel_order, hint_style, hint_metrics: GdkFontHintMetrics::On, variations: None })
    }

    pub fn screen(&self) -> GdkScreen { self.0.screen.clone() }
    pub(crate) fn shares_settings_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    pub fn observation(&self, name: &str) -> Result<SettingObservation, ToolkitError> {
        if let Some(v) = self.0.values.borrow().get(name).and_then(|s| s.last_key_value()).map(|(_, v)| v.clone()) {
            return Ok(v);
        }
        Ok(SettingObservation { value: self.1.schema(name)?.spec.default.clone(), source: SettingSource::Default, origin: None })
    }

    pub(crate) fn source_observation(&self, name: &str, source: SettingSource) -> Result<Option<SettingObservation>, ToolkitError> {
        self.1.schema(name)?;
        Ok(self.0.values.borrow().get(name).and_then(|v| v.get(&source)).cloned())
    }

    pub fn get(&self, name: &str) -> Result<SettingValue, ToolkitError> { Ok(self.observation(name)?.value) }
    pub fn property(&self, name: &str) -> Result<SettingValue, ToolkitError> { self.get(name) }
    pub fn set_property(&self, name: &str, value: SettingValue) -> Result<(), ToolkitError> {
        self.commit_source_value(name, value, SettingSource::Application, None, false, true)
    }

    pub(crate) fn set_property_value(&self, name: &str, value: SettingValue, origin: Option<&str>) -> Result<(), ToolkitError> {
        let input = match value {
            SettingValue::Integer(v) => SettingInput::Long(v),
            SettingValue::Float(v) => SettingInput::Float(v),
            SettingValue::Double(v) => SettingInput::Double(v),
            SettingValue::Expression(v) => SettingInput::Expression(v),
            SettingValue::Text(v) => SettingInput::String(v),
            _ => return Err(invalid_val()),
        };
        self.set_input_property(name, input, origin)
    }

    pub fn set_string_property(&self, name: &str, value: Option<&str>, origin: Option<&str>) -> Result<(), ToolkitError> {
        let v = value.ok_or_else(invalid_val)?;
        self.set_property_value(name, SettingValue::Text(Some(v.to_owned())), origin)
    }

    pub fn set_source_value(&self, name: &str, value: SettingValue, source: SettingSource, origin: Option<&str>) -> Result<(), ToolkitError> {
        self.commit_source_value(name, value, source, origin, false, true)
    }

    fn commit_source_value(&self, name: &str, value: SettingValue, source: SettingSource, origin: Option<&str>, queued: bool, notify: bool) -> Result<(), ToolkitError> {
        if source != SettingSource::Application && self.0.screen.display().is_closed() { return Err(screen_closed()); }
        if origin.is_some_and(|o| !valid_text(o)) { return Err(invalid_val()); }
        let schema = self.1.schema(name)?;
        if schema.spec.read_only && !queued { return Err(set_err(ErrorKind::PermissionDenied, "settings: read only")); }
        let value = schema.spec.domain.coerce(value)?;
        let previous = self.observation(name)?;
        self.0.values.borrow_mut().entry(name.to_owned()).or_default()
            .insert(source, SettingObservation { value, source, origin: origin.map(str::to_owned) });
        if notify && source >= previous.source { self.notify_change(name, previous)?; }
        Ok(())
    }

    fn notify_change(&self, name: &str, previous: SettingObservation) -> Result<(), ToolkitError> {
        let current = self.observation(name)?;
        self.notify(SettingNotification { name: name.to_owned(), previous, current });
        Ok(())
    }

    pub fn clear_source_value_if_origin(&self, name: &str, source: SettingSource, origin: &str) -> Result<bool, ToolkitError> {
        if self.0.screen.display().is_closed() { return Err(screen_closed()); }
        let previous = self.observation(name)?;
        let removed = {
            let mut values = self.0.values.borrow_mut();
            let Some(sources) = values.get_mut(name) else { return Ok(false); };
            sources.get(&source).is_some_and(|o| o.origin.as_deref() == Some(origin)).then(|| sources.remove(&source))
        };
        if removed.is_none() { return Ok(false); }
        if source >= previous.source { self.notify_change(name, previous)?; }
        Ok(true)
    }

    pub(crate) fn parse_and_set(&self, name: &str, text: &str, source: SettingSource, origin: Option<&str>) -> Result<(), ToolkitError> {
        if !valid_text(text) { return Err(invalid_val()); }
        let schema = self.1.schema(name)?;
        let value = if let Some(parser) = schema.parser.as_ref() {
            parser(text)?
        } else {
            match &schema.spec.domain {
                SettingDomain::Boolean => SettingValue::Boolean(match text.trim().to_ascii_lowercase().as_str() {
                    "1" | "t" | "true" | "y" | "yes" => true,
                    "0" | "f" | "false" | "n" | "no" => false,
                    _ => return Err(invalid_val()),
                }),
                SettingDomain::Integer { .. } | SettingDomain::SignedInteger { .. } => SettingValue::Integer(text.trim().parse().map_err(invalid)?),
                SettingDomain::UnsignedInteger { width, .. } => width.unsigned_value(text.trim().parse().map_err(invalid)?),
                SettingDomain::Enumeration(v) => SettingValue::Integer(i64::from(crate::style_values::rc_property_parse_enum(text, v).map_err(invalid)?)),
                SettingDomain::Flags(v) => SettingValue::Integer(i64::from(crate::style_values::rc_property_parse_flags(text, v).map_err(invalid)?)),
                SettingDomain::Boxed(_) => return Err(set_err(ErrorKind::InvalidText, "settings: parser required")),
                SettingDomain::Double { .. } | SettingDomain::Float { .. } => SettingValue::Double(text.trim().parse().map_err(invalid)?),
                SettingDomain::Text => SettingValue::Text(Some(text.to_owned())),
                SettingDomain::Colors => return Err(set_err(ErrorKind::PermissionDenied, "settings: read only")),
            }
        };
        self.set_source_value(name, value, source, origin)
    }

    pub fn connect_changed(&self, cb: impl Fn(&SettingNotification) + 'static) -> HandlerId { self.0.notify.connect(cb) }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.0.notify.disconnect(id) }
}

fn builtin_spec(name: &str, domain: SettingDomain, default: SettingValue, ignored: bool) -> SettingSpec {
    SettingSpec { name: name.to_owned(), domain, default, read_only: false, ignored }
}
fn int32_domain(minimum: i64, maximum: i64) -> SettingDomain {
    SettingDomain::SignedInteger { width: SettingIntegerWidth::Int32, minimum, maximum }
}

fn builtin_specs() -> Vec<SettingSpec> {
    let mut specs = Vec::new();
    let b = |n, d, ign| builtin_spec(n, SettingDomain::Boolean, SettingValue::Boolean(d), ign);
    let t = |n, d: Option<&str>, ign| builtin_spec(n, SettingDomain::Text, SettingValue::Text(d.map(str::to_owned)), ign);
    let i = |n, lo, hi, d, ign| builtin_spec(n, int32_domain(lo, hi), SettingValue::Integer(d), ign);

    for (n, d, ign) in [
        ("gtk-show-input-method-menu", false, true), ("gtk-show-unicode-menu", false, true),
        ("gtk-can-change-accels", false, true), ("gtk-keynav-wrap-around", true, true),
        ("gtk-keynav-cursor-only", false, true), ("gtk-touchscreen-mode", false, true),
        ("gtk-enable-animations", true, false), (ERROR_BELL_SETTING, DEFAULT_ERROR_BELL, false),
        ("gtk-entry-select-on-focus", true, false), ("gtk-button-images", false, false),
        (ALTERNATIVE_BUTTON_ORDER_SETTING, crate::dialog_actions::DEFAULT_ALTERNATIVE_BUTTON_ORDER, false),
        ("gtk-alternative-sort-arrows", false, false), (PREFER_DARK_THEME_SETTING, false, false),
        ("gtk-auto-mnemonics", true, true), ("gtk-cursor-blink", true, false),
        ("gtk-dialogs-use-header", false, false), ("gtk-enable-accels", true, false),
        ("gtk-enable-event-sounds", true, false), ("gtk-enable-input-feedback-sounds", true, false),
        ("gtk-enable-mnemonics", true, false), (ENABLE_PRIMARY_PASTE_SETTING, DEFAULT_ENABLE_PRIMARY_PASTE, false),
        ("gtk-enable-tooltips", true, true), ("gtk-keynav-use-caret", false, false),
        ("gtk-label-select-on-focus", true, false), ("gtk-menu-images", false, false),
        (OVERLAY_SCROLLING_SETTING, DEFAULT_OVERLAY_SCROLLING, false),
        (PRIMARY_BUTTON_WARPS_SLIDER_SETTING, DEFAULT_PRIMARY_BUTTON_WARPS_SLIDER, false),
        ("gtk-recent-files-enabled", true, false), ("gtk-shell-shows-app-menu", false, false),
        ("gtk-shell-shows-desktop", true, false), ("gtk-shell-shows-menubar", false, false),
        (SPLIT_CURSOR_SETTING, true, false),
    ] { specs.push(b(n, d, ign)); }

    for (n, lo, hi, d, ign) in [
        ("gtk-timeout-initial", 0, I32_MAX, 500, true), ("gtk-timeout-repeat", 0, I32_MAX, 50, true),
        ("gtk-timeout-expand", 0, I32_MAX, 500, true), ("gtk-tooltip-timeout", 0, I32_MAX, 500, true),
        ("gtk-tooltip-browse-timeout", 0, I32_MAX, 60, true), ("gtk-tooltip-browse-mode-timeout", 0, I32_MAX, 500, true),
        ("gtk-menu-bar-popup-delay", 0, I32_MAX, 0, true), ("gtk-menu-popup-delay", 0, I32_MAX, 225, true),
        ("gtk-menu-popdown-delay", 0, I32_MAX, 1000, true), ("gtk-recent-files-limit", -1, I32_MAX, 50, true),
        ("gtk-scrolled-window-placement", 0, 3, 0, true), ("gtk-visible-focus", 0, 2, 1, true),
        ("gtk-im-preedit-style", 0, 2, 1, true), ("gtk-im-status-style", 0, 2, 1, true),
        ("gtk-dnd-drag-threshold", 1, I32_MAX, DEFAULT_DND_DRAG_THRESHOLD, false),
        ("gtk-double-click-time", 0, I32_MAX, i64::from(DEFAULT_DOUBLE_CLICK_MILLISECONDS), false),
        ("gtk-double-click-distance", 0, I32_MAX, i64::from(DEFAULT_DOUBLE_CLICK_DISTANCE), false),
        ("gtk-long-press-time", 0, I32_MAX, i64::from(DEFAULT_LONG_PRESS_MILLISECONDS), false),
        ("gtk-cursor-blink-time", 100, I32_MAX, 1200, false), ("gtk-cursor-blink-timeout", 1, I32_MAX, 10, false),
        ("gtk-cursor-theme-size", 0, 128, 0, false), ("gtk-recent-files-max-age", -1, I32_MAX, 30, false),
        ("gtk-toolbar-icon-size", 0, 6, 3, true), ("gtk-toolbar-style", 0, 3, 3, true),
        (XFT_ANTIALIAS_SETTING, -1, 1, -1, false), ("gtk-xft-dpi", -1, 1024 * 1024, -1, false),
        (XFT_HINTING_SETTING, -1, 1, -1, false),
    ] { specs.push(i(n, lo, hi, d, ign)); }

    for (n, d, ign) in [
        ("gtk-fallback-icon-theme", None, true), ("gtk-file-chooser-backend", None, true),
        ("gtk-icon-sizes", None, true), ("gtk-color-scheme", Some(""), true),
        ("gtk-color-palette", Some(DEFAULT_LEGACY_COLOR_PALETTE), false),
        ("gtk-cursor-theme-name", None, false), ("gtk-decoration-layout", Some("menu:minimize,maximize,close"), false),
        ("gtk-font-name", Some("Sans 10"), false), (ICON_THEME_NAME_SETTING, Some(DEFAULT_ICON_THEME_NAME), false),
        (IM_MODULE_SETTING, None, false), (KEY_THEME_NAME_SETTING, None, false),
        ("gtk-menu-bar-accel", Some("F10"), false), (MODULES_SETTING, None, false),
        (PRINT_BACKENDS_SETTING, Some(DEFAULT_PRINT_BACKENDS), false),
        (PRINT_PREVIEW_COMMAND_SETTING, Some(DEFAULT_PRINT_PREVIEW_COMMAND), false),
        ("gtk-sound-theme-name", Some("freedesktop"), false), (THEME_NAME_SETTING, Some(DEFAULT_THEME_NAME), false),
        ("gtk-titlebar-double-click", Some("toggle-maximize"), false),
        ("gtk-titlebar-middle-click", Some("none"), false), ("gtk-titlebar-right-click", Some("menu"), false),
        (XFT_HINTSTYLE_SETTING, None, false), (XFT_RGBA_SETTING, None, false),
    ] { specs.push(t(n, d, ign)); }

    specs.push(SettingSpec { read_only: true, ..builtin_spec("color-hash", SettingDomain::Colors, SettingValue::Colors(BTreeMap::new()), true) });
    for n in ["gtk-entry-password-hint-timeout", FONTCONFIG_TIMESTAMP_SETTING] {
        specs.push(builtin_spec(n, SettingDomain::UnsignedInteger { width: SettingIntegerWidth::Int32, minimum: 0, maximum: u64::from(u32::MAX) }, SettingValue::Integer(0), false));
    }
    specs.push(builtin_spec(CURSOR_ASPECT_RATIO_SETTING, SettingDomain::Float { minimum: 0.0, maximum: 1.0 }, SettingValue::Double(f64::from(DEFAULT_CURSOR_ASPECT_RATIO)), false));

    for spec in &mut specs {
        if let Some(values) = builtin_enum_values(&spec.name) { spec.domain = SettingDomain::Enumeration(values); }
    }
    specs
}

fn builtin_enum_values(name: &str) -> Option<Vec<crate::style_values::RcEnumValue>> {
    let names: &[(&str, &str, i32)] = match name {
        "gtk-toolbar-style" => &[("GTK_TOOLBAR_ICONS", "icons", 0), ("GTK_TOOLBAR_TEXT", "text", 1), ("GTK_TOOLBAR_BOTH", "both", 2), ("GTK_TOOLBAR_BOTH_HORIZ", "both-horiz", 3)],
        "gtk-toolbar-icon-size" => &[("GTK_ICON_SIZE_INVALID", "invalid", 0), ("GTK_ICON_SIZE_MENU", "menu", 1), ("GTK_ICON_SIZE_SMALL_TOOLBAR", "small-toolbar", 2), ("GTK_ICON_SIZE_LARGE_TOOLBAR", "large-toolbar", 3), ("GTK_ICON_SIZE_BUTTON", "button", 4), ("GTK_ICON_SIZE_DND", "dnd", 5), ("GTK_ICON_SIZE_DIALOG", "dialog", 6)],
        "gtk-visible-focus" => &[("GTK_POLICY_ALWAYS", "always", 0), ("GTK_POLICY_AUTOMATIC", "automatic", 1), ("GTK_POLICY_NEVER", "never", 2), ("GTK_POLICY_EXTERNAL", "external", 3)],
        "gtk-scrolled-window-placement" => &[("GTK_CORNER_TOP_LEFT", "top-left", 0), ("GTK_CORNER_BOTTOM_LEFT", "bottom-left", 1), ("GTK_CORNER_TOP_RIGHT", "top-right", 2), ("GTK_CORNER_BOTTOM_RIGHT", "bottom-right", 3)],
        "gtk-im-preedit-style" => &[("GTK_IM_PREEDIT_NOTHING", "nothing", 0), ("GTK_IM_PREEDIT_CALLBACK", "callback", 1), ("GTK_IM_PREEDIT_NONE", "none", 2)],
        "gtk-im-status-style" => &[("GTK_IM_STATUS_NOTHING", "nothing", 0), ("GTK_IM_STATUS_CALLBACK", "callback", 1), ("GTK_IM_STATUS_NONE", "none", 2)],
        _ => return None,
    };
    Some(names.iter().map(|&(n, nick, value)| crate::style_values::RcEnumValue { value, name: n.to_owned(), nickname: nick.to_owned() }).collect())
}

fn boxed_settings_parser<T: std::any::Any>(parser: fn(&str) -> Result<T, ToolkitError>) -> Rc<SettingParser> {
    Rc::new(move |input| parser(input).map(|v| SettingValue::Boxed(SettingBoxedValue::new(v))).map_err(invalid))
}

fn settings_domain_parser(domain: &SettingDomain) -> Option<Rc<SettingParser>> {
    match domain {
        SettingDomain::Enumeration(v) => {
            let v = v.clone();
            Some(Rc::new(move |s| crate::style_values::rc_property_parse_enum(s, &v).map(|x| SettingValue::Integer(i64::from(x))).map_err(invalid)))
        }
        SettingDomain::Flags(v) => {
            let v = v.clone();
            Some(Rc::new(move |s| crate::style_values::rc_property_parse_flags(s, &v).map(|x| SettingValue::Integer(i64::from(x))).map_err(invalid)))
        }
        SettingDomain::Boxed(t) if *t == std::any::TypeId::of::<crate::gdk_values::GdkColor>() => Some(boxed_settings_parser(crate::style_values::rc_property_parse_color)),
        SettingDomain::Boxed(t) if *t == std::any::TypeId::of::<crate::widget_layout::Border>() => Some(boxed_settings_parser(crate::style_values::rc_property_parse_border)),
        SettingDomain::Boxed(t) if *t == std::any::TypeId::of::<crate::style_values::RcRequisition>() => Some(boxed_settings_parser(crate::style_values::rc_property_parse_requisition)),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SettingInput { Long(i64), Float(f32), Double(f64), String(Option<String>), Expression(Option<String>) }

#[derive(Clone, Debug, PartialEq)]
struct QueuedSetting { input: SettingInput, origin: Option<String>, source: SettingSource }

impl Settings {
    fn notify(&self, mut notification: SettingNotification) {
        if let Some(restart) = self.0.active_notifications.borrow().get(&notification.name).cloned() {
            restart.set(true);
            return;
        }
        let restart = Rc::new(Cell::new(true));
        self.0.active_notifications.borrow_mut().insert(notification.name.clone(), restart.clone());
        while restart.replace(false) {
            let Ok(current) = self.observation(&notification.name) else { break; };
            notification.current = current;
            let handlers = self.0.notify.snapshot_ids();
            self.0.notify.emit_in(&notification, &handlers, |_, ()| false, || restart.get());
        }
        self.0.active_notifications.borrow_mut().remove(&notification.name);
    }

    pub(crate) fn set_input_property(&self, name: &str, input: SettingInput, origin: Option<&str>) -> Result<(), ToolkitError> {
        self.set_source_input_property(name, input, origin, SettingSource::Application)
    }

    pub(crate) fn set_source_input_property(&self, name: &str, input: SettingInput, origin: Option<&str>, source: SettingSource) -> Result<(), ToolkitError> {
        if self.0.screen.display().is_closed() { return Err(screen_closed()); }
        if name.is_empty() || !valid_text(name) { return Err(set_err(ErrorKind::InvalidText, "settings: invalid name")); }
        if origin.is_some_and(|v| !valid_text(v)) { return Err(invalid_val()); }
        if matches!(&input, SettingInput::String(Some(t)) | SettingInput::Expression(Some(t)) if !valid_text(t)) {
            return Err(invalid_val());
        }
        let name: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'-' { char::from(b) } else { '-' }).collect();
        self.0.queued.borrow_mut().insert(name.clone(), QueuedSetting { input, origin: origin.map(str::to_owned), source });
        self.apply_queued_property(&name, true)
    }

    fn apply_queued_property(&self, name: &str, notify: bool) -> Result<(), ToolkitError> {
        let queued = self.0.queued.borrow().get(name).cloned().ok_or_else(|| set_err(ErrorKind::NotFound, "settings: unknown property"))?;
        let Ok(schema) = self.1.schema(name) else { return Ok(()); };
        let value = convert_queued_setting(&schema, &queued.input, &self.1.numeric_decimal_separator())?;
        self.commit_source_value(name, value, queued.source, queued.origin.as_deref(), true, notify)
    }
}

fn convert_queued_setting(schema: &SettingSchema, input: &SettingInput, sep: &str) -> Result<SettingValue, ToolkitError> {
    if let Some(parser) = &schema.parser {
        let token = match input {
            SettingInput::Long(v) => v.to_string(),
            SettingInput::Double(v) => crate::color::ascii_fixed_to_string(*v, 6, sep),
            SettingInput::String(v) => setting_quoted(v.as_deref().unwrap_or("")),
            SettingInput::Expression(Some(v)) => v.clone(),
            SettingInput::Float(_) | SettingInput::Expression(None) => return Err(invalid_val()),
        };
        return schema.spec.domain.coerce(parser(&token)?);
    }
    let value = match (&schema.spec.domain, input) {
        (SettingDomain::Boolean, SettingInput::Long(v)) => SettingValue::Boolean(*v != 0),
        (SettingDomain::Integer { .. }, SettingInput::Long(v)) => SettingValue::Integer(*v),
        (SettingDomain::SignedInteger { width, .. }, SettingInput::Long(v)) => SettingValue::Integer(width.cast_signed(*v)),
        (SettingDomain::SignedInteger { width, .. }, SettingInput::Float(v)) => SettingValue::Integer(setting_sized_integer(f64::from(*v), *width)?),
        (SettingDomain::SignedInteger { width, .. }, SettingInput::Double(v)) => SettingValue::Integer(setting_sized_integer(*v, *width)?),
        (SettingDomain::UnsignedInteger { width, .. }, SettingInput::Long(v)) => width.unsigned_value(width.cast_unsigned(*v)),
        (SettingDomain::UnsignedInteger { width, .. }, SettingInput::Float(v)) => width.unsigned_value(setting_unsigned(f64::from(*v), *width)?),
        (SettingDomain::UnsignedInteger { width, .. }, SettingInput::Double(v)) => width.unsigned_value(setting_unsigned(*v, *width)?),
        (SettingDomain::Enumeration(_), SettingInput::Long(v)) => SettingValue::Integer(i64::from(*v as i32)),
        (SettingDomain::Integer { .. }, SettingInput::Float(v)) => SettingValue::Integer(setting_integer(f64::from(*v))?),
        (SettingDomain::Integer { .. }, SettingInput::Double(v)) => SettingValue::Integer(setting_integer(*v)?),
        (SettingDomain::Double { .. }, SettingInput::Long(v)) => SettingValue::Double(*v as f64),
        (SettingDomain::Float { .. }, SettingInput::Long(v)) => SettingValue::Double(f64::from(*v as f32)),
        (SettingDomain::Double { .. } | SettingDomain::Float { .. }, SettingInput::Float(v)) => SettingValue::Double(f64::from(*v)),
        (SettingDomain::Double { .. } | SettingDomain::Float { .. }, SettingInput::Double(v)) => SettingValue::Double(*v),
        (SettingDomain::Text, SettingInput::Long(v)) => SettingValue::Text(Some(v.to_string())),
        (SettingDomain::Text, SettingInput::Float(v)) => SettingValue::Text(Some(crate::color::ascii_fixed_to_string(f64::from(*v), 6, sep))),
        (SettingDomain::Text, SettingInput::Double(v)) => SettingValue::Text(Some(crate::color::ascii_fixed_to_string(*v, 6, sep))),
        (SettingDomain::Text, SettingInput::String(v) | SettingInput::Expression(v)) => SettingValue::Text(v.clone()),
        _ => return Err(invalid_val()),
    };
    schema.spec.domain.coerce(value)
}

fn setting_sized_integer(value: f64, width: SettingIntegerWidth) -> Result<i64, ToolkitError> {
    let v = value.trunc();
    let (lo, hi) = width.signed_bounds();
    if !v.is_finite() || v < lo as f64
        || (width == SettingIntegerWidth::Long64 && v >= SETTINGS_I64_UPPER_EXCLUSIVE)
        || (width != SettingIntegerWidth::Long64 && v > hi as f64) { return Err(invalid_val()); }
    Ok(v as i64)
}

fn setting_unsigned(value: f64, width: SettingIntegerWidth) -> Result<u64, ToolkitError> {
    let v = value.trunc();
    if !v.is_finite() || v < 0.0
        || (width == SettingIntegerWidth::Long64 && v >= SETTINGS_U64_UPPER_EXCLUSIVE)
        || (width != SettingIntegerWidth::Long64 && v > width.unsigned_maximum() as f64) { return Err(invalid_val()); }
    Ok(v as u64)
}

fn setting_integer(v: f64) -> Result<i64, ToolkitError> {
    if !v.is_finite() || v < i64::MIN as f64 || v >= SETTINGS_I64_UPPER_EXCLUSIVE { return Err(invalid_val()); }
    Ok(v as i64)
}

fn setting_quoted(value: &str) -> String {
    use std::fmt::Write;
    let mut q = String::from('"');
    for b in value.bytes() {
        match b {
            b'\n' => q.push_str("\\n"), b'\r' => q.push_str("\\r"), b'\t' => q.push_str("\\t"),
            b'\x08' => q.push_str("\\b"), b'\x0c' => q.push_str("\\f"), b'\x0b' => q.push_str("\\v"),
            b'\\' => q.push_str("\\\\"), b'"' => q.push_str("\\\""),
            b' '..=b'~' => q.push(char::from(b)),
            _ => { let _ = write!(q, "\\{b:03o}"); }
        }
    }
    q.push('"');
    q
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettingsDirectories {
    pub home: PathBuf,
    pub user_data: PathBuf,
    pub user_config: PathBuf,
    pub system_data: Vec<PathBuf>,
    pub system_config: Vec<PathBuf>,
    pub data_prefix: PathBuf,
    pub sysconf: PathBuf,
}

impl SettingsDirectories {
    pub fn from_environment() -> Self {
        let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty());
        let home = var("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        let list = |n: &str, d: &str| -> Vec<PathBuf> {
            std::env::split_paths(&var(n).unwrap_or_else(|| d.into())).filter(|p| !p.as_os_str().is_empty()).collect()
        };
        Self {
            user_data: var("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from),
            user_config: var("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from),
            system_data: list("XDG_DATA_DIRS", "/usr/local/share/:/usr/share/"),
            system_config: list("XDG_CONFIG_DIRS", "/etc/xdg"),
            data_prefix: var("GTK_DATA_PREFIX").map_or_else(|| PathBuf::from("/usr"), PathBuf::from),
            sysconf: PathBuf::from("/etc"),
            home,
        }
    }

    pub(crate) fn settings_files(&self) -> Vec<PathBuf> {
        let mut files = vec![
            self.data_prefix.join("share/gtk-3.0/settings.ini"),
            self.sysconf.join("gtk-3.0/settings.ini"),
        ];
        files.extend(self.system_config.iter().rev().map(|d| d.join("gtk-3.0/settings.ini")));
        files.push(self.user_config.join("gtk-3.0/settings.ini"));
        files
    }

    pub(crate) fn user_css_file(&self) -> PathBuf { self.user_config.join("gtk-3.0/gtk.css") }

    pub fn icon_search_path(&self) -> Vec<PathBuf> {
        let mut paths = vec![self.user_data.join("icons"), self.home.join(".icons")];
        paths.extend(self.system_data.iter().map(|p| p.join("icons")));
        paths.extend(self.system_data.iter().map(|p| p.join("pixmaps")));
        paths
    }

    pub fn find_theme(&self, name: &str, variant: Option<&str>) -> Option<PathBuf> {
        let mut bases = vec![self.user_data.join("themes").join(name), self.home.join(".themes").join(name)];
        bases.extend(self.system_data.iter().map(|d| d.join("themes").join(name)));
        bases.push(self.data_prefix.join("share/themes").join(name));
        let file = variant.map_or_else(|| "gtk.css".to_owned(), |v| format!("gtk-{v}.css"));
        bases.iter().find_map(|base| {
            let mut minor = Some(crate::application::get_minor_version());
            while let Some(cur) = minor {
                let ver = if cur < 14 { 0 } else { cur };
                let path = base.join(format!("gtk-{}.{ver}", crate::application::get_major_version())).join(&file);
                if path.exists() { return Some(path); }
                minor = ver.checked_sub(2);
            }
            None
        })
    }
}

fn parse_ini_group(text: &str, group: &str) -> Option<Vec<(String, String)>> {
    let (mut in_group, mut found, mut entries) = (false, false, Vec::<(String, String)>::new());
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with(';') { continue; }
        if let Some(name) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_group = name == group; found |= in_group; continue;
        }
        if !in_group { continue; }
        if let Some((k, v)) = line.split_once('=') {
            let (k, v) = (k.trim().to_owned(), v.trim_start().to_owned());
            if let Some(slot) = entries.iter_mut().find(|(x, _)| x == &k) { slot.1 = v; } else { entries.push((k, v)); }
        }
    }
    found.then_some(entries)
}

impl Settings {
    pub(crate) fn load_from_key_file(&self, path: &Path, source: SettingSource) -> Result<(), ToolkitError> {
        let text = std::fs::read_to_string(path).map_err(|e| ToolkitError::message(ErrorDomain::Settings, ErrorKind::Io, format!("settings key file: read: {e:?}")))?;
        let entries = parse_ini_group(&text, "Settings").ok_or_else(|| set_err(ErrorKind::NotFound, "settings key file: missing group"))?;
        let origin = path.to_string_lossy();
        for (key, raw) in &entries {
            let Ok(schema) = self.1.schema(key) else { warn_settings_file(&format!("Unknown key {key} in {origin}")); continue; };
            let input = match &schema.spec.domain {
                SettingDomain::Boolean => match raw.trim_end() { "true" | "1" => Some(SettingInput::Long(1)), "false" | "0" => Some(SettingInput::Long(0)), _ => None },
                SettingDomain::Integer { .. } | SettingDomain::SignedInteger { .. } | SettingDomain::UnsignedInteger { .. } => raw.trim().parse::<i32>().ok().map(|v| SettingInput::Long(i64::from(v))),
                SettingDomain::Double { .. } | SettingDomain::Float { .. } => raw.trim_start().parse::<f64>().ok().map(SettingInput::Double),
                _ => Some(SettingInput::Expression(Some(raw.to_owned()))),
            };
            if let Err(err) = input.ok_or_else(invalid_val).and_then(|i| self.set_source_input_property(key, i, Some(&origin), source)) {
                warn_settings_file(&format!("Error setting {key} in {origin}: {err}"));
            }
        }
        Ok(())
    }

    pub(crate) fn load_default_files(&self, directories: &SettingsDirectories) {
        for path in directories.settings_files() {
            if path.exists() {
                if let Err(err) = self.load_from_key_file(&path, SettingSource::Default) {
                    warn_settings_file(&format!("{}: {err}", path.display()));
                }
            }
        }
    }

    fn text_setting(&self, name: &str) -> Option<String> {
        match self.get(name) { Ok(SettingValue::Text(Some(v))) => Some(v), _ => None }
    }
    fn boolean_setting(&self, name: &str) -> bool { matches!(self.get(name), Ok(SettingValue::Boolean(true))) }
    fn integer_setting(&self, name: &str) -> Option<i64> {
        match self.get(name) { Ok(SettingValue::Integer(v)) => Some(v), Ok(SettingValue::Unsigned(v)) => i64::try_from(v).ok(), _ => None }
    }

    pub fn theme_name(&self) -> (String, Option<String>) {
        if let Some(theme) = std::env::var("GTK_THEME").ok().filter(|t| !t.is_empty()) {
            return match theme.rsplit_once(':') { Some((n, v)) => (n.to_owned(), Some(v.to_owned())), None => (theme, None) };
        }
        let variant = self.boolean_setting(PREFER_DARK_THEME_SETTING).then(|| "dark".to_owned());
        let name = self.text_setting(THEME_NAME_SETTING).filter(|n| !n.is_empty()).unwrap_or_else(|| DEFAULT_THEME_NAME.to_owned());
        (name, variant)
    }

    pub fn print_backend_names(&self) -> Vec<String> {
        self.text_setting(PRINT_BACKENDS_SETTING).unwrap_or_default().split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned).collect()
    }

    pub fn print_preview_command(&self) -> Option<String> { self.text_setting(PRINT_PREVIEW_COMMAND_SETTING) }

    pub(crate) fn bind_style(&self, environment: &crate::style_context::StyleEnvironment, providers: &crate::css::CssProviders, directories: &SettingsDirectories) -> SettingsStyleBinding {
        let user = crate::css::CssProvider::new();
        let user_file = directories.user_css_file();
        if user_file.is_file() { let _ = user.load_from_path(&user_file, STYLE_PROVIDER_PRIORITY_USER); }
        environment.add_css_provider_for_screen(&self.screen(), &user, STYLE_PROVIDER_PRIORITY_USER);
        let inner = Rc::new(StyleBindingInner {
            settings: self.clone(), environment: environment.clone(), providers: providers.clone(), directories: directories.clone(),
            theme: RefCell::new(None), key_theme: RefCell::new(None), user,
            fontconfig_timestamp: Cell::new(self.integer_setting(FONTCONFIG_TIMESTAMP_SETTING)), handler: Cell::new(None),
        });
        let weak = Rc::downgrade(&inner);
        inner.handler.set(Some(self.connect_changed(move |c| {
            let Some(i) = weak.upgrade() else { return; };
            match c.name.as_str() {
                THEME_NAME_SETTING | PREFER_DARK_THEME_SETTING => i.update_theme(),
                KEY_THEME_NAME_SETTING => i.update_key_theme(),
                FONTCONFIG_TIMESTAMP_SETTING => i.update_fontconfig(),
                _ => {}
            }
        })));
        inner.update_theme();
        inner.update_key_theme();
        SettingsStyleBinding(inner)
    }

    pub(crate) fn bind_icon_theme(&self, theme: &crate::icon_theme::IconTheme, directories: &SettingsDirectories) -> Result<SettingsIconThemeBinding, crate::icon_theme::IconThemeError> {
        theme.set_screen(Some(&self.screen()))?;
        if theme.get_search_path().is_empty() { theme.set_search_path(&directories.icon_search_path())?; }
        apply_icon_theme_name(self, theme)?;
        let (weak, reg, theme) = (Rc::downgrade(&self.0), self.1.clone(), theme.clone());
        let handler = self.connect_changed(move |c| {
            if c.name == ICON_THEME_NAME_SETTING {
                if let Some(i) = weak.upgrade() { let _ = apply_icon_theme_name(&Settings(i, reg.clone()), &theme); }
            }
        });
        Ok(SettingsIconThemeBinding { settings: self.clone(), handler })
    }

    pub(crate) fn bind_im_modules(&self, registry: &crate::im_context::ImModuleRegistry) -> SettingsImModuleBinding {
        apply_im_module(self, registry);
        let (weak, reg, im_reg) = (Rc::downgrade(&self.0), self.1.clone(), registry.clone());
        let handler = self.connect_changed(move |c| {
            if c.name == IM_MODULE_SETTING {
                if let Some(i) = weak.upgrade() { apply_im_module(&Settings(i, reg.clone()), &im_reg); }
            }
        });
        SettingsImModuleBinding { settings: self.clone(), handler }
    }
}

fn warn_settings_file(msg: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr().lock(), "Hex Toolkit settings: {msg}");
}

fn apply_icon_theme_name(settings: &Settings, theme: &crate::icon_theme::IconTheme) -> Result<(), crate::icon_theme::IconThemeError> {
    let name = settings.text_setting(ICON_THEME_NAME_SETTING).filter(|n| !n.is_empty()).unwrap_or_else(|| DEFAULT_ICON_THEME_NAME.to_owned());
    theme.set_custom_theme(Some(&name))
}

fn apply_im_module(settings: &Settings, registry: &crate::im_context::ImModuleRegistry) {
    let env = std::env::var("GTK_IM_MODULE").ok();
    let sel = env.as_deref().and_then(|l| registry.lookup_context_id(l, ':'))
        .or_else(|| settings.text_setting(IM_MODULE_SETTING).and_then(|l| registry.lookup_context_id(&l, ':')));
    let _ = registry.select_default_context(sel.as_deref());
}

struct StyleBindingInner {
    settings: Settings,
    environment: crate::style_context::StyleEnvironment,
    providers: crate::css::CssProviders,
    directories: SettingsDirectories,
    theme: RefCell<Option<crate::css::CssProvider>>,
    key_theme: RefCell<Option<crate::css::CssProvider>>,
    user: crate::css::CssProvider,
    fontconfig_timestamp: Cell<Option<i64>>,
    handler: Cell<Option<HandlerId>>,
}

impl Drop for StyleBindingInner {
    fn drop(&mut self) {
        if let Some(h) = self.handler.take() { self.settings.disconnect(h); }
        let screen = self.settings.screen();
        for p in [self.theme.get_mut().take(), self.key_theme.get_mut().take()].iter().flatten().chain([&self.user]) {
            self.environment.remove_css_provider_for_screen(&screen, p);
        }
    }
}

const BUILTIN_GTK4_LIGHT_CSS: &str = r#"
window { background-color: #edeef0; color: #202329; font-size: 14px; }
window.popup { background-color: transparent; }
button { background-color: @button_face; color: #202329; border: 1px solid @border_default; border-radius: 6px; padding: 5px 9px; }
button:hover { background-color: #d8e5f8; border-color: #3869bb; }
button:active { background-color: #bfd6f6; border-color: #2b5499; }
button:checked { background-color: #ced9eb; border-color: #41659f; color: #243a60; }
button:checked label { color: #243a60; }
button:focus, entry:focus { border-color: #3869bb; }
button:disabled, entry:disabled { color: #8c93a0; background-color: #f3f4f6; }
button:disabled:checked, button:disabled:checked label { color: #64738b; }
entry { background-color: #ffffff; color: #202329; border: 1px solid #abb2be; border-radius: 6px; padding: 5px 9px; }
textview, text { background-color: #ffffff; color: #202329; }
textview selection, text selection, entry selection { background-color: #bfd6fb; color: #10274a; }
scrollbar { background-color: #f3f4f5; }
scrollbar button { min-width: 12px; min-height: 12px; padding: 1px; border: 0; border-radius: 3px; background-color: transparent; }
scrollbar button:hover { background-color: #e2e5ea; border: 0; }
scrollbar button:active { background-color: #cfd4dc; border: 0; }
switch { background-color: #8a9099; border-radius: 10px; padding: 2px; }
switch:checked { background-color: #316bca; }
switch slider { background-color: #ffffff; border-radius: 8px; }
scrollbar slider { background-color: #8a9099; min-width: 8px; min-height: 8px; border-radius: 4px; }
scrollbar.vertical slider { min-height: 20px; }
scrollbar.horizontal slider { min-width: 20px; }
scrollbar:hover slider { background-color: #687789; }
menu { background-color: #ffffff; color: #2e3436; border: 1px solid #d5d7dc; border-radius: 12px; padding: 6px; min-width: 144px; }
menuitem { background-color: transparent; color: #2e3436; border-radius: 6px; padding: 4px 10px; min-height: 24px; margin: 1px 0; }
menuitem:hover, menuitem:selected { background-color: #d8e5f8; color: #1e2226; }
menuitem arrow { min-width: 12px; min-height: 12px; margin-left: 8px; }
menuitem arrow.left { margin-left: 0; margin-right: 8px; }
menuitem:disabled, menuitem:disabled label, menuitem:disabled accelerator, menuitem:disabled arrow { color: #9a9fa8; }
menu separator { min-height: 1px; background-color: #e4e6ea; margin: 4px 6px; }
menubar { background-color: #f6f6f7; color: #2e3436; border-bottom: 1px solid #dcdee2; padding: 0 6px; }
menubar > menuitem { border-radius: 6px; padding: 5px 10px; margin: 0 1px; }
menubar > menuitem:hover, menubar > menuitem:selected { background-color: #d8e5f8; color: #1e2226; }
headerbar, .titlebar { padding: 0 6px; min-height: 46px; border: 0; border-bottom: 1px solid #bfb8b1; color: #2e3436; background-color: #dfdcd8; background-image: linear-gradient(to top, #dad6d2, #e1dedb); box-shadow: inset 0 1px rgba(255, 255, 255, 0.8); }
headerbar:backdrop, .titlebar:backdrop { border-bottom-color: #d5d0cc; color: #929595; background-color: #f6f5f4; background-image: none; }
headerbar .title { padding: 0 12px; font-weight: bold; }
headerbar.default-decoration { min-height: 47px; padding: 0; border: 0px solid transparent; border-bottom: 1px solid rgba(56, 59, 68, 0.20); border-radius: 20px 20px 0px 0px; color: #282b31; background-color: #e8e8e9; background-image: linear-gradient(180deg, #e8e8e9, #d9dadd); box-shadow: 0px 1px 0px rgba(255, 255, 255, 0.64); }
window.maximized headerbar.default-decoration, window.fullscreen headerbar.default-decoration { border-radius: 0px; }
headerbar.default-decoration:backdrop { background-color: #eeeff1; background-image: none; color: #6e737e; }
headerbar.default-decoration .title { font-family: Ubuntu, Cantarell, "Noto Sans", sans-serif; font-size: 16px; font-weight: 700; letter-spacing: -0.24px; color: #282b31; padding: 0; }
headerbar.default-decoration.compact .title { font-size: 15px; letter-spacing: -0.22px; }
button.titlebutton { border: 1px solid transparent; border-radius: 9999px; padding: 6px; margin: 0 2px; min-width: 0; min-height: 0; color: #2e3436; background-color: transparent; background-image: none; box-shadow: none; }
button.titlebutton:backdrop { color: #929595; }
button.titlebutton:hover { border-color: #cdc7c2; background-color: #f6f5f4; }
button.titlebutton:active { border-color: #cdc7c2; background-color: #d6d1cd; }
headerbar.default-decoration button.titlebutton { min-width: 27px; min-height: 27px; padding: 0; margin: 0; border: 0px solid transparent; border-radius: 9999px; color: #262932; background-color: rgba(255, 255, 255, 0.48); background-image: none; box-shadow: inset 0px 1px 0px rgba(255, 255, 255, 0.32), 0px 1px 2px rgba(36, 38, 51, 0.035); transition-property: background-color, color; transition-duration: 140ms; transition-timing-function: ease; }
headerbar.default-decoration button.titlebutton:hover { background-color: rgba(255, 255, 255, 0.94); border: 0px solid transparent; }
headerbar.default-decoration button.titlebutton:active { background-color: rgba(232, 232, 232, 0.94); border: 0px solid transparent; }
headerbar.default-decoration button.titlebutton.close:hover { background-color: #c43d4a; color: #ffffff; border: 0px solid transparent; }
headerbar.default-decoration button.titlebutton.close:hover image { color: #ffffff; }
headerbar.default-decoration button.titlebutton.close:active { background-color: #b23743; color: #ffffff; border: 0px solid transparent; }
headerbar.default-decoration button.titlebutton.close:active image { color: #ffffff; }
headerbar.default-decoration button.titlebutton:focus { outline-color: #4667a0; outline-style: solid; outline-width: 2px; outline-offset: 1px; border: 0px solid transparent; }
calendar { background-color: #f4f6f9; color: #1b1e25; border: 1px solid #b5bcc7; border-radius: 10px; padding: 8px; }
calendar.header { background-color: transparent; border: 0; color: #1b1e25; font-weight: bold; }
calendar.button { background-color: transparent; border: 0; border-radius: 6px; color: #1b1e25; }
calendar.button:hover { background-color: #e4ebf5; }
calendar.highlight { background-color: transparent; color: #1b1e25; }
calendar:selected { background-color: #2b67d1; color: #ffffff; border-radius: 6px; }
calendar:hover { background-color: #e4ebf5; color: #1b1e25; border-radius: 6px; }
calendar:indeterminate { color: #6e7582; }
calendar:focus { outline-color: #2b67d1; outline-style: solid; outline-width: 2px; }
calendar:disabled { background-color: #f3f4f6; border-color: #d0d5dd; color: #9aa1ad; }
label.section-heading { font-family: Ubuntu, Cantarell, "Noto Sans", sans-serif; font-size: 15px; font-weight: 700; letter-spacing: -0.15px; color: #2b3039; background-color: transparent; }
"#;

const BUILTIN_GTK4_DARK_CSS: &str = r#"
window { background-color: #272a30; color: #eceff4; font-size: 14px; }
window.popup { background-color: transparent; }
notebook > header { background-color: #202328; }
notebook tab { background-color: #30353d; }
notebook tab:hover { background-color: #394961; }
notebook tab:checked { background-color: #444d5c; border-bottom-color: #73baff; }
button { background-color: @button_face; color: #eceff4; border: 1px solid @border_default; border-radius: 6px; padding: 5px 9px; }
button:hover { background-color: #294360; border-color: #4cc2ff; color: #ffffff; }
button:active { background-color: #1f3650; border-color: #38a8e8; color: #ffffff; }
button:checked { background-color: #354764; border-color: #4e76b8; color: #f2f6ff; }
button:checked label { color: #f2f6ff; }
button:focus, entry:focus { border-color: #4cc2ff; }
button:disabled, entry:disabled { color: #7c8391; background-color: #2c3038; }
button:disabled:checked, button:disabled:checked label { color: #9eadc4; }
entry { background-color: #22252b; color: #eceff4; border: 1px solid #4c5361; border-radius: 6px; padding: 5px 9px; }
textview, text { background-color: #22252b; color: #eceff4; }
textview selection, text selection, entry selection { background-color: #394961; color: #ffffff; }
scrollbar { background-color: #23262c; }
scrollbar button { min-width: 12px; min-height: 12px; padding: 1px; border: 0; border-radius: 3px; background-color: transparent; color: #b5bdc9; }
scrollbar button:hover { background-color: #363c46; border: 0; }
scrollbar button:active { background-color: #454d5a; border: 0; }
switch { background-color: #5c6370; border-radius: 10px; padding: 2px; }
switch:checked { background-color: #316bca; }
switch slider { background-color: #ffffff; border-radius: 8px; }
scrollbar slider { background-color: #5c6370; min-width: 8px; min-height: 8px; border-radius: 4px; }
scrollbar.vertical slider { min-height: 20px; }
scrollbar.horizontal slider { min-width: 20px; }
scrollbar:hover slider { background-color: #7c8594; }
menu { background-color: #2e3239; color: #eceff4; border: 1px solid #454b56; border-radius: 12px; padding: 6px; min-width: 144px; }
menuitem { background-color: transparent; color: #eceff4; border-radius: 6px; padding: 4px 10px; min-height: 24px; margin: 1px 0; }
menuitem:hover, menuitem:selected { background-color: #3f4550; color: #ffffff; }
menuitem arrow { min-width: 12px; min-height: 12px; margin-left: 8px; }
menuitem arrow.left { margin-left: 0; margin-right: 8px; }
menuitem:disabled, menuitem:disabled label, menuitem:disabled accelerator, menuitem:disabled arrow { color: #7c8391; }
menu separator { min-height: 1px; background-color: #434954; margin: 4px 6px; }
menubar { background-color: #23262c; color: #eceff4; border-bottom: 1px solid #383d46; padding: 0 6px; }
menubar > menuitem { border-radius: 6px; padding: 5px 10px; margin: 0 1px; }
menubar > menuitem:hover, menubar > menuitem:selected { background-color: #294360; color: #ffffff; }
headerbar, .titlebar { padding: 0 6px; min-height: 46px; border: 0; border-bottom: 1px solid #070707; color: #eeeeec; background-color: #2b2b2b; background-image: linear-gradient(to top, #262626, #2b2b2b); box-shadow: inset 0 1px rgba(255, 255, 255, 0.07); }
headerbar:backdrop, .titlebar:backdrop { border-bottom-color: #202020; color: #919190; background-color: #353535; background-image: none; }
headerbar .title { padding: 0 12px; font-weight: bold; }
headerbar.default-decoration { min-height: 47px; padding: 0; border: 0px solid transparent; border-bottom: 1px solid rgba(11, 12, 16, 0.47); border-radius: 20px 20px 0px 0px; color: #eaecf2; background-color: #30333b; background-image: linear-gradient(180deg, #30333b, #272a31); box-shadow: 0px 1px 0px rgba(255, 255, 255, 0.094); }
window.maximized headerbar.default-decoration, window.fullscreen headerbar.default-decoration { border-radius: 0px; }
headerbar.default-decoration:backdrop { background-color: #24262c; background-image: none; color: #9aa0ae; }
headerbar.default-decoration .title { font-family: Ubuntu, Cantarell, "Noto Sans", sans-serif; font-size: 16px; font-weight: 700; letter-spacing: -0.24px; color: #eaecf2; padding: 0; }
headerbar.default-decoration.compact .title { font-size: 15px; letter-spacing: -0.22px; }
button.titlebutton { border: 1px solid transparent; border-radius: 9999px; padding: 6px; margin: 0 2px; min-width: 0; min-height: 0; color: #eeeeec; background-color: transparent; background-image: none; box-shadow: none; }
button.titlebutton:backdrop { color: #919190; }
button.titlebutton:hover { border-color: #1b1b1b; background-color: #353535; }
button.titlebutton:active { border-color: #1b1b1b; background-color: #1e1e1e; }
headerbar.default-decoration button.titlebutton { min-width: 27px; min-height: 27px; padding: 0; margin: 0; border: 0px solid transparent; border-radius: 9999px; color: #ebeef5; background-color: rgba(255, 255, 255, 0.11); background-image: none; box-shadow: inset 0px 1px 0px rgba(255, 255, 255, 0.125), 0px 1px 2px rgba(0, 0, 0, 0.14); transition-property: background-color, color; transition-duration: 140ms; transition-timing-function: ease; }
headerbar.default-decoration button.titlebutton:hover { background-color: rgba(255, 255, 255, 0.25); border: 0px solid transparent; }
headerbar.default-decoration button.titlebutton:active { background-color: rgba(232, 232, 232, 0.25); border: 0px solid transparent; }
headerbar.default-decoration button.titlebutton.close:hover { background-color: #c43d4a; color: #ffffff; border: 0px solid transparent; }
headerbar.default-decoration button.titlebutton.close:hover image { color: #ffffff; }
headerbar.default-decoration button.titlebutton.close:active { background-color: #b23743; color: #ffffff; border: 0px solid transparent; }
headerbar.default-decoration button.titlebutton.close:active image { color: #ffffff; }
headerbar.default-decoration button.titlebutton:focus { outline-color: #6d98df; outline-style: solid; outline-width: 2px; outline-offset: 1px; border: 0px solid transparent; }
calendar { background-color: #242830; color: #eceff4; border: 1px solid #454b56; border-radius: 10px; padding: 8px; }
calendar.header { background-color: transparent; border: 0; color: #eceff4; font-weight: bold; }
calendar.button { background-color: transparent; border: 0; border-radius: 6px; color: #eceff4; }
calendar.button:hover { background-color: #343d4d; }
calendar.highlight { background-color: transparent; color: #eceff4; }
calendar:selected { background-color: #3574e2; color: #ffffff; border-radius: 6px; }
calendar:hover { background-color: #323b4a; color: #eceff4; border-radius: 6px; }
calendar:indeterminate { color: #7c8494; }
calendar:focus { outline-color: #73baff; outline-style: solid; outline-width: 2px; }
calendar:disabled { background-color: #2a2e36; border-color: #3a404a; color: #6a7180; }
label.section-heading { font-family: Ubuntu, Cantarell, "Noto Sans", sans-serif; font-size: 15px; font-weight: 700; letter-spacing: -0.15px; color: #eaecf2; background-color: transparent; }
"#;

fn builtin_theme_css(variant: Option<&str>) -> &'static str {
    use crate::theme::Theme;
    use std::sync::LazyLock;
    static LIGHT: LazyLock<String> = LazyLock::new(|| Theme::light().with_button_defaults(BUILTIN_GTK4_LIGHT_CSS));
    static DARK: LazyLock<String> = LazyLock::new(|| Theme::dark().with_button_defaults(BUILTIN_GTK4_DARK_CSS));
    if variant == Some("dark") { &DARK } else { &LIGHT }
}

impl StyleBindingInner {
    fn load_named(&self, name: &str, variant: Option<&str>) -> (crate::css::CssProvider, Option<PathBuf>) {
        if let Some(named) = self.providers.get_named(name, variant) {
            let dir = named.theme_directory();
            return (named, dir);
        }
        if let Some(path) = self.directories.find_theme(name, variant) {
            let provider = crate::css::CssProvider::new();
            let _ = provider.load_from_path(&path, STYLE_PROVIDER_PRIORITY_THEME);
            if provider.stylesheet().rule_count() == 0 && variant != Some("keys") {
                let _ = provider.load_from_data(builtin_theme_css(variant), STYLE_PROVIDER_PRIORITY_THEME);
            }
            return (provider, path.parent().map(Path::to_path_buf));
        }
        if variant.is_some() && name != DEFAULT_THEME_NAME { return self.load_named(name, None); }
        if name != DEFAULT_THEME_NAME { return self.load_named(DEFAULT_THEME_NAME, variant); }
        let provider = crate::css::CssProvider::new();
        if variant != Some("keys") { let _ = provider.load_from_data(builtin_theme_css(variant), STYLE_PROVIDER_PRIORITY_THEME); }
        (provider, None)
    }

    fn replace(&self, slot: &RefCell<Option<crate::css::CssProvider>>, next: Option<crate::css::CssProvider>) {
        let screen = self.settings.screen();
        let unchanged = match (&*slot.borrow(), &next) { (Some(a), Some(b)) => a.same_provider(b), (None, None) => true, _ => false };
        if unchanged { return; }
        if let Some(new) = &next { self.environment.add_css_provider_for_screen(&screen, new, STYLE_PROVIDER_PRIORITY_THEME); }
        if let Some(old) = slot.replace(next) { self.environment.remove_css_provider_for_screen(&screen, &old); }
    }

    fn update_theme(&self) {
        let (name, variant) = self.settings.theme_name();
        let (provider, dir) = self.load_named(&name, variant.as_deref());
        self.replace(&self.theme, Some(provider));
        if let Some(path) = dir.map(|d| d.join("settings.ini")).filter(|p| p.exists()) {
            if let Err(err) = self.settings.load_from_key_file(&path, SettingSource::Theme) {
                warn_settings_file(&format!("{}: {err}", path.display()));
            }
        }
    }

    fn update_key_theme(&self) {
        let next = self.settings.text_setting(KEY_THEME_NAME_SETTING).filter(|n| !n.is_empty()).map(|n| self.load_named(&n, Some("keys")).0);
        self.replace(&self.key_theme, next);
    }

    fn update_fontconfig(&self) {
        let ts = self.settings.integer_setting(FONTCONFIG_TIMESTAMP_SETTING);
        if self.fontconfig_timestamp.replace(ts) != ts { self.environment.reset_widgets(&self.settings.screen()); }
    }
}

#[allow(dead_code)]
pub(crate) struct SettingsStyleBinding(Rc<StyleBindingInner>);

pub(crate) struct SettingsIconThemeBinding { settings: Settings, handler: HandlerId }
impl Drop for SettingsIconThemeBinding { fn drop(&mut self) { self.settings.disconnect(self.handler); } }

pub(crate) struct SettingsImModuleBinding { settings: Settings, handler: HandlerId }
impl Drop for SettingsImModuleBinding { fn drop(&mut self) { self.settings.disconnect(self.handler); } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_light_and_dark_themes_parse_cleanly() {
        let light = crate::css::CssStylesheet::parse(builtin_theme_css(None), STYLE_PROVIDER_PRIORITY_THEME).expect("valid built-in light CSS");
        let dark = crate::css::CssStylesheet::parse(builtin_theme_css(Some("dark")), STYLE_PROVIDER_PRIORITY_THEME).expect("valid built-in dark CSS");
        assert!(light.rule_count() > 0);
        assert!(dark.rule_count() > 0);
    }
}
