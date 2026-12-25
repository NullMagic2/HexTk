//! GTK program initialization, option parsing, module registry, and per-display services.

use crate::application::ApplicationRuntime;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::{GdkNativeDisplay, GdkNativeDisplayManager};
use crate::settings::{Settings, SettingsDirectories};
use crate::signal::HandlerId;
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::rc::Rc;

pub(crate) const GTK_DISPLAY_OPEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const MIT_COOKIE_NAME: &[u8] = b"MIT-MAGIC-COOKIE-1";
const XAUTH_FAMILY_LOCAL: u16 = 256;
const XAUTH_FAMILY_WILD: u16 = 65535;
const DEBUG_SEPARATORS: [char; 5] = [':', ';', ',', ' ', '\t'];
const IGNORED_MODULES: [&str; 2] = ["gail", "atk-bridge"];
const SETUID_MESSAGE: &str = "This process is currently running setuid or setgid.\nThis is not a \
supported use of GTK+. You must create a helper\nprogram instead. For further details, see:\n\n    \
http://www.gtk.org/setuid.html\n\nRefusing to initialize GTK+.";

const GTK_DEBUG_KEYS: [(&str, u32); 22] = [
    ("misc", 1 << 0), ("plugsocket", 1 << 1), ("text", 1 << 2), ("tree", 1 << 3),
    ("updates", 1 << 4), ("keybindings", 1 << 5), ("multihead", 1 << 6), ("modules", 1 << 7),
    ("geometry", 1 << 8), ("icontheme", 1 << 9), ("printing", 1 << 10), ("builder", 1 << 11),
    ("size-request", 1 << 12), ("no-css-cache", 1 << 13), ("baselines", 1 << 14),
    ("pixel-cache", 1 << 15), ("no-pixel-cache", 1 << 16), ("interactive", 1 << 17),
    ("touchscreen", 1 << 18), ("actions", 1 << 19), ("resize", 1 << 20), ("layout", 1 << 21),
];

const GTK_OPTIONS: [(&str, bool); 4] = [
    ("gtk-module", true), ("g-fatal-warnings", false), ("gtk-debug", true), ("gtk-no-debug", true),
];

fn parse_debug_string(value: &str, keys: &[(&str, u32)]) -> u32 {
    if value.trim() == "help" {
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "Supported debug values:");
        for (name, _) in keys { let _ = write!(stderr, " {name}"); }
        let _ = writeln!(stderr, " all help");
        return 0;
    }
    let tokens: Vec<&str> = value.split(DEBUG_SEPARATORS).filter(|t| !t.is_empty()).collect();
    let selected = tokens.iter().fold(0, |acc, tok| {
        keys.iter().find(|(n, _)| n.eq_ignore_ascii_case(tok)).map_or(acc, |(_, b)| acc | b)
    });
    if tokens.iter().any(|t| t.eq_ignore_ascii_case("all")) {
        keys.iter().fold(0, |acc, (_, b)| acc | b) & !selected
    } else {
        selected
    }
}

fn warn(message: &str) {
    let _ = writeln!(std::io::stderr().lock(), "Hex Toolkit: {message}");
}

fn running_setuid() -> bool {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else { return false; };
    status.lines().any(|line| {
        line.strip_prefix("Uid:").or_else(|| line.strip_prefix("Gid:")).is_some_and(|ids| {
            let mut f = ids.split_whitespace();
            f.next() != f.next()
        })
    })
}

fn read_xauth_field<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (len, rest) = data.split_first_chunk::<2>()?;
    let len = usize::from(u16::from_be_bytes(*len));
    let (field, rest) = (rest.get(..len)?, rest.get(len..)?);
    *data = rest;
    Some(field)
}

pub fn xauthority_cookie(display_name: &str) -> Option<crate::x11::X11Cookie> {
    let display = crate::x11::X11Display::parse(display_name).ok()?;
    let path = std::env::var_os("XAUTHORITY").filter(|p| !p.is_empty()).map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".Xauthority")))?;
    let file = std::fs::read(path).ok()?;
    let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let number = display.display.to_string();
    let mut data = file.as_slice();
    while !data.is_empty() {
        let (fam, rest) = data.split_first_chunk::<2>()?;
        data = rest;
        let family = u16::from_be_bytes(*fam);
        let (addr, entry_num, name, cookie) = (
            read_xauth_field(&mut data)?, read_xauth_field(&mut data)?,
            read_xauth_field(&mut data)?, read_xauth_field(&mut data)?,
        );
        let host_ok = family == XAUTH_FAMILY_WILD || (family == XAUTH_FAMILY_LOCAL && addr == hostname.trim().as_bytes());
        let num_ok = entry_num.is_empty() || entry_num == number.as_bytes();
        if host_ok && num_ok && name == MIT_COOKIE_NAME {
            return Some(crate::x11::X11Cookie::from_bytes(cookie.try_into().ok()?));
        }
    }
    None
}

#[derive(Clone)]
pub struct GtkModuleRegistry(Rc<RefCell<Vec<String>>>);

impl GtkModuleRegistry {
    pub fn new(_manager: &GdkNativeDisplayManager) -> Self { Self(Rc::new(RefCell::new(Vec::new()))) }

    pub fn load_modules(&self, list: &str) -> Vec<String> {
        for name in list.split(':').filter(|n| !n.is_empty() && !IGNORED_MODULES.contains(n)) {
            warn(&format!("Failed to load module \"{name}\""));
        }
        Vec::new()
    }

    fn bind_settings(&self, settings: &Settings) -> ModuleSettingsBinding {
        let refresh = |reg: &Self, s: &Settings| {
            if let Ok(crate::settings::SettingValue::Text(Some(l))) = s.get(crate::settings::MODULES_SETTING) {
                reg.load_modules(&l);
            }
        };
        refresh(self, settings);
        let (reg, s_clone) = (self.clone(), settings.clone());
        let handler = settings.connect_changed(move |ch| {
            if ch.name == crate::settings::MODULES_SETTING { refresh(&reg, &s_clone); }
        });
        ModuleSettingsBinding { settings: settings.clone(), handler }
    }
}

struct ModuleSettingsBinding { settings: Settings, handler: HandlerId }
impl Drop for ModuleSettingsBinding {
    fn drop(&mut self) { self.settings.disconnect(self.handler); }
}

struct GtkDisplayServices {
    display: GdkNativeDisplay,
    _style: crate::settings::SettingsStyleBinding,
    _icon_theme: Option<crate::settings::SettingsIconThemeBinding>,
    _modules: ModuleSettingsBinding,
    _im_modules: crate::settings::SettingsImModuleBinding,
}

#[doc(hidden)]
pub struct InitInner {
    runtime: ApplicationRuntime,
    gdk: crate::gdk_program::GdkInitialization,
    directories: SettingsDirectories,
    style: crate::style_context::StyleEnvironment,
    css: crate::css::CssProviders,
    translations: crate::localization::TranslationContext,
    directions: crate::widget::WidgetDirectionDefaults,
    modules: GtkModuleRegistry,
    setlocale: Cell<bool>,
    pre_initialized: Cell<bool>,
    initialized: Cell<bool>,
    fatal_warnings: Cell<bool>,
    modules_argument: RefCell<Option<String>>,
    services: RefCell<Vec<GtkDisplayServices>>,
    handlers: RefCell<Vec<HandlerId>>,
}

impl Drop for InitInner {
    fn drop(&mut self) {
        let manager = self.runtime.display_manager();
        for h in self.handlers.get_mut().drain(..) { manager.disconnect(h); }
    }
}

#[derive(Clone)]
pub struct GtkInitialization(Rc<InitInner>);

crate::impl_rc_handle!(GtkInitialization => InitInner);
pub(crate) type WeakGtkInitialization = crate::handle::WeakHandle<GtkInitialization>;

impl GtkInitialization {
    pub fn new(runtime: &ApplicationRuntime) -> Self {
        if let Some(existing) = runtime.gtk_initialization() { return existing; }
        let manager = runtime.display_manager();
        let style = runtime.window_environment().style_environment();
        let resources = runtime.resource_registry().namespace();
        style.set_image_resources(Some(&resources));
        let _ = runtime.window_environment().icon_theme().set_resource_provider(Some(Rc::new(resources)));
        let init = Self(Rc::new(InitInner {
            runtime: runtime.clone(),
            gdk: crate::gdk_program::GdkInitialization::new(&manager),
            directories: SettingsDirectories::from_environment(),
            style,
            css: crate::css::CssProviders::new(),
            translations: crate::localization::TranslationContext::new(),
            directions: crate::widget::WidgetDirectionDefaults::default(),
            modules: GtkModuleRegistry::new(&manager),
            setlocale: Cell::new(true),
            pre_initialized: Cell::new(false),
            initialized: Cell::new(false),
            fatal_warnings: Cell::new(false),
            modules_argument: RefCell::new(None),
            services: RefCell::new(Vec::new()),
            handlers: RefCell::new(Vec::new()),
        }));
        runtime.register_gtk_initialization(init.downgrade());
        init
    }

    pub fn downgrade(&self) -> WeakGtkInitialization { crate::handle::RcHandle::downgrade(self) }
    pub fn runtime(&self) -> ApplicationRuntime { self.0.runtime.clone() }
    pub fn style_environment(&self) -> crate::style_context::StyleEnvironment { self.0.style.clone() }
    pub fn translations(&self) -> crate::localization::TranslationContext { self.0.translations.clone() }
    pub fn direction_defaults(&self) -> crate::widget::WidgetDirectionDefaults { self.0.directions.clone() }
    pub fn modules(&self) -> GtkModuleRegistry { self.0.modules.clone() }
    pub(crate) fn is_initialized(&self) -> bool { self.0.initialized.get() }

    fn pre_parse(&self) {
        if self.0.pre_initialized.replace(true) { return; }
        let languages = if self.0.setlocale.get() {
            crate::localization::MessageLanguages::from_environment()
        } else {
            crate::localization::MessageLanguages::from_resolved(&["C"])
        };
        match languages {
            Ok(langs) => {
                let locale = langs.names().first().cloned().unwrap_or_else(|| "C".to_owned());
                self.0.translations.set_languages(langs, &locale);
            }
            Err(_) => warn("Locale not supported by C library.\n\tUsing the fallback 'C' locale."),
        }
        if let Ok(val) = std::env::var("GTK_DEBUG") {
            self.0.runtime.set_display_debug_flags(None, parse_debug_string(&val, &GTK_DEBUG_KEYS));
        }
        if let Ok(val) = std::env::var("GTK_MODULES") {
            self.0.modules_argument.replace(Some(val));
        }
    }

    fn apply_gtk_option(&self, name: &str, value: Option<&str>) {
        let debug = |v: Option<&str>| parse_debug_string(v.unwrap_or(""), &GTK_DEBUG_KEYS);
        let flags = self.0.runtime.get_display_debug_flags(None);
        match name {
            "gtk-module" => if let Some(val) = value.filter(|v| !v.is_empty()) {
                let mut arg = self.0.modules_argument.borrow_mut();
                match arg.as_mut() {
                    Some(list) => { list.push(':'); list.push_str(val); }
                    None => *arg = Some(val.to_owned()),
                }
            },
            "g-fatal-warnings" => self.0.fatal_warnings.set(true),
            "gtk-debug" => self.0.runtime.set_display_debug_flags(None, flags | debug(value)),
            "gtk-no-debug" => self.0.runtime.set_display_debug_flags(None, flags & !debug(value)),
            _ => {}
        }
    }

    fn post_parse(&self, arguments: &[String]) {
        if self.0.initialized.replace(true) { return; }
        self.0.modules.0.replace(arguments.to_vec());
        let dir = match crate::localization::get_locale_direction(&self.0.translations) {
            Ok(crate::text_attributes::TextDirection::RightToLeft) => crate::widget_layout::WidgetLayoutDirection::RightToLeft,
            _ => crate::widget_layout::WidgetLayoutDirection::LeftToRight,
        };
        let _ = self.0.directions.set_default_direction(dir);
        if let Some(list) = self.0.modules_argument.take() { drop(self.0.modules.load_modules(&list)); }
        let manager = self.0.runtime.display_manager();
        if let Some(events) = self.0.runtime.event_runtime() {
            events.install_display_tooltips();
            let weak_ev = events.downgrade();
            manager.event_queues().handler_set(Some(Rc::new(move |ev: &crate::gdk_event::GdkEvent| {
                if let Some(e) = weak_ev.upgrade() { let _ = e.main_do_event(ev); }
            })));
        }
        let weak = Rc::downgrade(&self.0);
        let opened = manager.connect_display_opened(move |d| {
            if let Some(inner) = weak.upgrade() { GtkInitialization(inner).install_display(d); }
        });
        self.0.handlers.borrow_mut().push(opened);
        for d in manager.list_displays() { self.install_display(&d); }
    }

    fn install_display(&self, display: &GdkNativeDisplay) {
        self.0.services.borrow_mut().retain(|e| !e.display.is_closed());
        if self.0.services.borrow().iter().any(|e| e.display.identity() == display.identity() && !display.is_closed()) {
            return;
        }
        let Ok(settings) = display.get_settings() else { return; };
        settings.load_default_files(&self.0.directories);
        display.watch_native_settings(&self.0.runtime.context());
        let style = settings.bind_style(&self.0.style, &self.0.css, &self.0.directories);
        let icon_theme = settings.bind_icon_theme(&self.0.runtime.window_environment().icon_theme(), &self.0.directories).ok();
        let modules = self.0.modules.bind_settings(&settings);
        let im_modules = settings.bind_im_modules(&crate::im_context::ImModuleRegistry::get_default());
        self.0.services.borrow_mut().push(GtkDisplayServices {
            display: display.clone(), _style: style, _icon_theme: icon_theme, _modules: modules, _im_modules: im_modules,
        });
    }

    pub(crate) async fn parse_args(&self, arguments: &mut Vec<String>) -> bool {
        if self.is_initialized() { return self.open_default_display(arguments).await.is_ok(); }
        if running_setuid() { warn(SETUID_MESSAGE); return false; }
        if let Err(err) = self.parse_gtk_and_gdk_options(arguments) {
            warn(&err.to_string());
            self.post_parse(arguments);
        }
        true
    }

    fn parse_gtk_and_gdk_options(&self, arguments: &mut Vec<String>) -> Result<(), ToolkitError> {
        self.pre_parse();
        let mut kept = Vec::with_capacity(arguments.len());
        let (mut i, mut sep) = (0, false);
        while i < arguments.len() {
            let arg = arguments[i].clone();
            i += 1;
            if i == 1 { kept.push(arg); continue; }
            if arg == "--" { sep = true; kept.extend(arguments[i - 1..].iter().cloned()); break; }
            if let Some(long) = arg.strip_prefix("--") {
                let (name, inline) = long.split_once('=').map_or((long, None), |(n, v)| (n, Some(v.to_owned())));
                if let Some(&(opt, takes)) = GTK_OPTIONS.iter().find(|s| s.0 == name) {
                    let value = match (takes, inline) {
                        (false, _) => None,
                        (true, Some(v)) => Some(v),
                        (true, None) => {
                            let v = arguments.get(i).cloned().ok_or_else(|| {
                                ToolkitError::message(ErrorDomain::Toolkit, ErrorKind::NotFound, format!("gtk init: missing value: \"--{opt}\""))
                            })?;
                            i += 1;
                            Some(v)
                        }
                    };
                    self.apply_gtk_option(opt, value.as_deref());
                    continue;
                }
            }
            kept.push(arg);
        }
        *arguments = kept;
        self.0.gdk.program().parse_args(arguments).map_err(|e| {
            ToolkitError::message(ErrorDomain::Toolkit, ErrorKind::InvalidArgument, format!("gtk init: gdk: {e:?}"))
        })?;
        if sep {
            if let Some(pos) = arguments.iter().skip(1).position(|a| a == "--").map(|p| p + 1) {
                let after = &arguments[pos + 1..];
                if !((pos > 1 && !after.is_empty()) || after.iter().any(|a| a.starts_with('-'))) {
                    arguments.remove(pos);
                }
            }
        }
        self.post_parse(arguments);
        Ok(())
    }

    pub async fn init_check(&self, arguments: &mut Vec<String>) -> bool {
        self.parse_args(arguments).await && self.open_default_display(arguments).await.is_ok()
    }

    pub async fn init(&self, arguments: &mut Vec<String>) -> GdkNativeDisplay {
        if self.init_check(arguments).await {
            if let Some(d) = self.0.runtime.display_manager().get_default_display() { return d; }
        }
        warn(&format!("cannot open display: {}", self.display_name()));
        std::process::exit(1);
    }

    fn display_name(&self) -> String {
        let p = self.0.gdk.program();
        p.get_display_arg_name().or_else(|| p.preferred_env_display_name()).unwrap_or_default()
    }

    async fn open_default_display(&self, arguments: &mut Vec<String>) -> Result<GdkNativeDisplay, ToolkitError> {
        if let Some(d) = self.0.runtime.display_manager().get_default_display() { return Ok(d); }
        let name = self.display_name();
        let cookie = xauthority_cookie(&name)
            .or_else(|| std::env::var("DISPLAY").ok().as_deref().and_then(xauthority_cookie));
        self.0.gdk.init_check(arguments, cookie, GTK_DISPLAY_OPEN_TIMEOUT).await.map_err(|_| {
            ToolkitError::message(ErrorDomain::Toolkit, ErrorKind::InvalidArgument, format!("gtk init: cannot open display: {name:?}"))
        })
    }
}
