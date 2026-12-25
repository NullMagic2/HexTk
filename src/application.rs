//! Module: hex_toolkit.application
//! Purpose: Own application windows, action accelerators, menu models, runtime services, and desktop session lifecycle.
//! Architecture: Explicit startup/runtime authority replaces implicit process globals.
//! Session monitoring uses a dedicated Rust desktop-bus worker.

use crate::accelerator::{
    AcceleratorClosure, AcceleratorFlags, AcceleratorGroup, AcceleratorKey, AcceleratorPolicy,
};
use crate::action::DetailedActionName;
use crate::alignment::Alignment;
use crate::box_layout::BoxOrientation;
use crate::desktop_bus::{BusMessage, BusMessageKind, BusValue as V, DesktopBusConnection};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::image::ImageGicon;
use crate::menu::MenuEnvironment;
use crate::signal::{HandlerId, Signal};
use crate::variant::VariantValue;
use crate::widget::{WidgetChange, WidgetError, WidgetState};
use crate::widget_box::WidgetBox;
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

const APPLICATION_MENU_SPACING: i16 = 6;
const SHELL_SHOWS_APP_MENU: &str = "gtk-shell-shows-app-menu";
const SHELL_SHOWS_MENUBAR: &str = "gtk-shell-shows-menubar";
const DEFAULT_APP_MENU_TITLE: &str = "Application";
const MAX_APPLICATION_ID_BYTES: usize = 255;

fn app_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, kind, msg)
}

fn app_fmt(kind: ErrorKind, prefix: &str, err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Io, kind, format!("{prefix}: {err:?}"))
}

fn validate_text(text: &str) -> Result<(), ToolkitError> {
    if text.is_empty() || text.contains('\0') {
        Err(app_err(ErrorKind::InvalidText, "application: invalid name"))
    } else {
        Ok(())
    }
}

/// Declared GTK source API revision, shared with Builder requirement handling; not Cargo's version.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GtkApiVersion {
    pub major: u32,
    pub minor: u32,
    pub micro: u32,
}

impl GtkApiVersion {
    pub const SOURCE: Self = Self { major: 3, minor: 24, micro: 52 };

    pub const fn accepts_builder_requirement(self, major: u32, minor: u32) -> bool {
        major < self.major || (major == self.major && minor <= self.minor)
    }
}

const GTK_VERSION_AGE_RADIX: u32 = 100;
const GTK_SOURCE_BINARY_AGE: u32 =
    GTK_VERSION_AGE_RADIX * GtkApiVersion::SOURCE.minor + GtkApiVersion::SOURCE.micro;
const GTK_SOURCE_INTERFACE_AGE: u32 = 32;

pub const fn get_major_version() -> u32 { GtkApiVersion::SOURCE.major }
pub const fn get_minor_version() -> u32 { GtkApiVersion::SOURCE.minor }
pub const fn get_micro_version() -> u32 { GtkApiVersion::SOURCE.micro }
pub const fn get_binary_age() -> u32 { GTK_SOURCE_BINARY_AGE }
pub const fn get_interface_age() -> u32 { GTK_SOURCE_INTERFACE_AGE }

pub const fn check_version(major: u32, minor: u32, micro: u32) -> Option<&'static str> {
    let actual = GTK_SOURCE_BINARY_AGE as i32;
    let required = minor.wrapping_mul(GTK_VERSION_AGE_RADIX).wrapping_add(micro) as i32;
    if major > get_major_version() {
        Some("GTK+ version too old (major mismatch)")
    } else if major < get_major_version() {
        Some("GTK+ version too new (major mismatch)")
    } else if required < actual - get_binary_age() as i32 {
        Some("GTK+ version too new (micro mismatch)")
    } else if required > actual {
        Some("GTK+ version too old (micro mismatch)")
    } else {
        None
    }
}

/// Number of per-display debug flag slots, as in GTK.
pub const MAX_GTK_DEBUG_DISPLAYS: usize = 4;

#[derive(Default)]
struct RuntimeDebugSlot {
    display: Option<crate::gdk_desktop::GdkDisplay>,
    flags: u32,
}

struct RuntimeDebug {
    manager: crate::gdk_desktop::GdkNativeDisplayManager,
    slots: RefCell<[RuntimeDebugSlot; MAX_GTK_DEBUG_DISPLAYS]>,
}

#[derive(Clone, Default)]
pub struct ApplicationRuntime(Rc<RuntimeInner>);

struct RuntimeInner {
    owners: RefCell<BTreeMap<OwnerId, Weak<ApplicationInner>>>,
    bodies: RefCell<BTreeMap<OwnerId, Weak<ApplicationWindowInner>>>,
    debug: RuntimeDebug,
    app_menu_preference: Cell<Option<bool>>,
    context: crate::context::MainContext,
    main_loop: crate::context::MainLoop,
    window_environment: crate::window_group::WindowEnvironment,
    resources: RefCell<Vec<crate::resource_registry::BuilderResources>>,
    gtk_init: RefCell<Option<crate::toolkit_init::WeakGtkInitialization>>,
}

impl RuntimeInner {
    fn new(
        manager: crate::gdk_desktop::GdkNativeDisplayManager,
        context: crate::context::MainContext,
    ) -> Self {
        manager.attach_event_context(&context);
        let main_loop = context.default_main_loop().unwrap_or_else(|| {
            let main_loop = crate::context::MainLoop::new(context.clone());
            context
                .set_default_main_loop(&main_loop)
                .expect("the loop iterates this context");
            main_loop
        });
        let window_environment = crate::window_group::WindowEnvironment::new();
        window_environment.set_native_services(Some(crate::window_group::WindowNativeServices {
            displays: manager.clone(),
            events: crate::context::EventRuntime::with_main_loop(main_loop.clone()),
        }));
        Self {
            owners: RefCell::default(),
            bodies: RefCell::default(),
            debug: RuntimeDebug { manager, slots: RefCell::default() },
            app_menu_preference: Cell::new(None),
            context,
            main_loop,
            window_environment,
            resources: RefCell::default(),
            gtk_init: RefCell::new(None),
        }
    }
}

impl Default for RuntimeInner {
    fn default() -> Self {
        Self::new(
            crate::gdk_desktop::GdkNativeDisplayManager::new(),
            crate::context::MainContext::new(),
        )
    }
}

impl ApplicationRuntime {
    pub fn register_resources(&self, resources: crate::resource_registry::BuilderResources) {
        self.resource_registry().register(resources.clone());
        self.0.resources.borrow_mut().insert(0, resources);
    }

    pub fn resource_registry(&self) -> crate::resource_registry::ResourceRegistry {
        crate::resource_registry::ResourceRegistry::get_default()
    }

    pub fn with_context(
        manager: &crate::gdk_desktop::GdkNativeDisplayManager,
        context: crate::context::MainContext,
    ) -> Self {
        Self(Rc::new(RuntimeInner::new(manager.clone(), context)))
    }

    pub fn with_display_manager(manager: &crate::gdk_desktop::GdkNativeDisplayManager) -> Self {
        Self::with_context(manager, crate::context::MainContext::new())
    }

    pub fn window_environment(&self) -> crate::window_group::WindowEnvironment {
        self.0.window_environment.clone()
    }

    pub fn context(&self) -> crate::context::MainContext {
        self.0.context.clone()
    }

    pub fn main_loop(&self) -> crate::context::MainLoop {
        self.0.main_loop.clone()
    }

    pub fn event_runtime(&self) -> Option<crate::context::EventRuntime> {
        self.0.window_environment.native_services().map(|s| s.events)
    }

    fn app_menu_preference(&self) -> Result<Option<bool>, ToolkitError> {
        use crate::settings::SettingValue;
        if let Some(value) = self.0.app_menu_preference.get() {
            return Ok(Some(value));
        }
        let Some(settings) = self.0.debug.manager.get_default_settings()? else {
            return Ok(None);
        };
        let boolean = |name| match settings.get(name)? {
            SettingValue::Boolean(value) => Ok(value),
            _ => Err(ToolkitError::new(
                ErrorDomain::Settings,
                ErrorKind::InvalidArgument,
                "settings: invalid value",
            )),
        };
        let preference = boolean(SHELL_SHOWS_APP_MENU)? && !boolean(SHELL_SHOWS_MENUBAR)?;
        self.0.app_menu_preference.set(Some(preference));
        Ok(Some(preference))
    }

    pub fn display_manager(&self) -> crate::gdk_desktop::GdkNativeDisplayManager {
        self.0.debug.manager.clone()
    }

    pub(crate) fn gtk_initialization(&self) -> Option<crate::toolkit_init::GtkInitialization> {
        self.0
            .gtk_init
            .borrow()
            .as_ref()
            .and_then(crate::toolkit_init::WeakGtkInitialization::upgrade)
    }

    pub(crate) fn register_gtk_initialization(
        &self,
        init: crate::toolkit_init::WeakGtkInitialization,
    ) {
        self.0.gtk_init.replace(Some(init));
    }

    fn default_display(&self) -> Option<crate::gdk_desktop::GdkDisplay> {
        self.0.debug.manager.get_default_display().map(|d| d.identity())
    }

    pub fn get_debug_flags(&self) -> u32 {
        self.get_display_debug_flags(self.default_display().as_ref())
    }

    pub fn get_display_debug_flags(&self, display: Option<&crate::gdk_desktop::GdkDisplay>) -> u32 {
        self.0
            .debug
            .slots
            .borrow()
            .iter()
            .find(|slot| slot.display.as_ref() == display)
            .map_or(0, |slot| slot.flags)
    }

    pub fn set_debug_flags(&self, flags: u32) {
        self.set_display_debug_flags(self.default_display().as_ref(), flags);
    }

    pub fn set_display_debug_flags(
        &self,
        display: Option<&crate::gdk_desktop::GdkDisplay>,
        flags: u32,
    ) {
        let mut slots = self.0.debug.slots.borrow_mut();
        for slot in slots.iter_mut() {
            if slot.display.is_none() {
                slot.display = display.cloned();
            }
            if slot.display.as_ref() == display {
                slot.flags = flags;
                return;
            }
        }
    }
}

pub fn get_debug_flags(runtime: &ApplicationRuntime) -> u32 { runtime.get_debug_flags() }
pub fn set_debug_flags(runtime: &ApplicationRuntime, flags: u32) { runtime.set_debug_flags(flags); }

#[derive(Clone)]
pub struct ApplicationMenuItem {
    pub label: String,
    pub submenu: Option<ApplicationMenu>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ApplicationMenuHideWhen {
    #[default]
    Never,
    ActionMissing,
    ActionDisabled,
}

#[derive(Clone)]
pub enum ApplicationMenuEntry {
    Item(ApplicationMenuItem),
    NamedAction {
        label: String,
        action: String,
        target: Option<crate::action::WidgetActionTarget>,
        submenu: Option<ApplicationMenu>,
        hidden_when: ApplicationMenuHideWhen,
    },
    Section {
        label: Option<String>,
        model: ApplicationMenu,
    },
    WithIcon {
        entry: Box<ApplicationMenuEntry>,
        icon: Arc<ImageGicon>,
    },
    WithAccelerator {
        entry: Box<ApplicationMenuEntry>,
        accelerator: String,
    },
    WithAttribute {
        entry: Box<ApplicationMenuEntry>,
        attribute: ApplicationMenuAttribute,
    },
}

#[derive(Clone)]
pub enum ApplicationMenuAttribute {
    ActionNamespace(String),
    DisplayHint(String),
    TextDirection(Option<crate::widget_layout::WidgetLayoutDirection>),
    VerbIcon(Arc<ImageGicon>),
    SubmenuAction(String),
}

impl ApplicationMenuEntry {
    pub fn with_icon(self, icon: Arc<ImageGicon>) -> Self {
        Self::WithIcon { entry: Box::new(self), icon }
    }

    pub fn with_accelerator(self, accelerator: String) -> Self {
        Self::WithAccelerator { entry: Box::new(self), accelerator }
    }

    pub fn with_attribute(self, attribute: ApplicationMenuAttribute) -> Self {
        Self::WithAttribute { entry: Box::new(self), attribute }
    }

    pub(crate) fn attribute<T>(
        &self,
        select: impl Fn(&ApplicationMenuAttribute) -> Option<T> + Copy,
    ) -> Option<T> {
        match self {
            Self::WithAttribute { entry, attribute } => {
                select(attribute).or_else(|| entry.attribute(select))
            }
            Self::WithIcon { entry, .. } | Self::WithAccelerator { entry, .. } => {
                entry.attribute(select)
            }
            _ => None,
        }
    }

    pub(crate) fn presented_entry(&self) -> (&Self, Option<&Arc<ImageGicon>>) {
        match self {
            Self::WithIcon { entry, icon } => (entry.presented_entry().0, Some(icon)),
            Self::WithAccelerator { entry, .. } | Self::WithAttribute { entry, .. } => {
                entry.presented_entry()
            }
            _ => (self, None),
        }
    }

    fn child_model(&self) -> Option<&ApplicationMenu> {
        match self.presented_entry().0 {
            Self::Item(item) => item.submenu.as_ref(),
            Self::NamedAction { submenu, .. } => submenu.as_ref(),
            Self::Section { model, .. } => Some(model),
            _ => None,
        }
    }
}

fn validate_menu_icon(icon: &ImageGicon) -> Result<(), ToolkitError> {
    match icon {
        ImageGicon::Custom(_) | ImageGicon::File(_) => Ok(()),
        ImageGicon::Themed(names) if names.is_empty() => {
            Err(app_err(ErrorKind::InvalidText, "application: invalid name"))
        }
        ImageGicon::Themed(names) => names.iter().try_for_each(|name| validate_text(name)),
        ImageGicon::Bytes { mime_type, .. } => validate_text(mime_type),
    }
}

#[derive(Clone)]
pub struct ApplicationMenu(Rc<MenuModel>);

struct MenuModel {
    id: Option<String>,
    entries: RefCell<Vec<ApplicationMenuEntry>>,
    revision: Cell<u64>,
    changed: Signal<ApplicationMenuChange>,
}

#[derive(Clone)]
pub struct ApplicationMenuChange {
    pub model: ApplicationMenu,
    pub revision: u64,
    pub position: usize,
    pub removed: usize,
    pub added: usize,
}

impl ApplicationMenu {
    pub fn new(id: Option<&str>, items: Vec<ApplicationMenuItem>) -> Result<Self, ToolkitError> {
        Self::from_entries(id, items.into_iter().map(ApplicationMenuEntry::Item).collect())
    }

    pub fn from_entries(
        id: Option<&str>,
        entries: Vec<ApplicationMenuEntry>,
    ) -> Result<Self, ToolkitError> {
        if let Some(id) = id {
            validate_text(id)?;
        }
        Self::validate_entries(&entries, None)?;
        Ok(Self(Rc::new(MenuModel {
            id: id.map(str::to_owned),
            entries: RefCell::new(entries),
            revision: Cell::new(0),
            changed: Signal::new(),
        })))
    }

    fn validate_entries(
        entries: &[ApplicationMenuEntry],
        root: Option<&ApplicationMenu>,
    ) -> Result<(), ToolkitError> {
        for entry in entries {
            match entry {
                ApplicationMenuEntry::WithAccelerator { entry, accelerator } => {
                    validate_text(accelerator)?;
                    if AcceleratorPolicy::default().parse(accelerator)?.keyval == 0 {
                        return Err(app_err(ErrorKind::InvalidText, "application: invalid name"));
                    }
                    Self::validate_entries(std::slice::from_ref(entry.as_ref()), root)?;
                    continue;
                }
                ApplicationMenuEntry::WithIcon { entry, icon } => {
                    validate_menu_icon(icon)?;
                    Self::validate_entries(std::slice::from_ref(entry.as_ref()), root)?;
                    continue;
                }
                ApplicationMenuEntry::WithAttribute { entry, attribute } => {
                    match attribute {
                        ApplicationMenuAttribute::ActionNamespace(text)
                        | ApplicationMenuAttribute::DisplayHint(text)
                        | ApplicationMenuAttribute::SubmenuAction(text) => validate_text(text)?,
                        ApplicationMenuAttribute::VerbIcon(icon) => validate_menu_icon(icon)?,
                        ApplicationMenuAttribute::TextDirection(_) => {}
                    }
                    Self::validate_entries(std::slice::from_ref(entry.as_ref()), root)?;
                    continue;
                }
                ApplicationMenuEntry::Item(item) => validate_text(&item.label)?,
                ApplicationMenuEntry::NamedAction { label, action, .. } => {
                    validate_text(label)?;
                    validate_text(action)?;
                }
                ApplicationMenuEntry::Section { label, .. } => {
                    label.as_deref().map(validate_text).transpose()?;
                }
            }
            if let Some(child) = entry.child_model() {
                if root.is_some_and(|root| root.shares_model_with(child)) {
                    return Err(app_err(ErrorKind::Stale, "application: stale operation"));
                }
                Self::validate_entries(&child.entries(), root)?;
            }
        }
        Ok(())
    }

    pub fn id(&self) -> Option<&str> { self.0.id.as_deref() }
    pub fn shares_model_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn revision(&self) -> u64 { self.0.revision.get() }
    pub fn entries(&self) -> Vec<ApplicationMenuEntry> { self.0.entries.borrow().clone() }
    pub fn n_items(&self) -> usize { self.0.entries.borrow().len() }
    pub fn entry(&self, position: usize) -> Option<ApplicationMenuEntry> {
        self.0.entries.borrow().get(position).cloned()
    }

    pub fn items(&self) -> Vec<ApplicationMenuItem> {
        self.0
            .entries
            .borrow()
            .iter()
            .filter_map(|e| match e.presented_entry().0 {
                ApplicationMenuEntry::Item(item) => Some(item.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn set_entries(&self, entries: Vec<ApplicationMenuEntry>) -> Result<(), ToolkitError> {
        self.splice(0, self.n_items(), entries)
    }

    pub fn splice(
        &self,
        position: usize,
        removed: usize,
        entries: Vec<ApplicationMenuEntry>,
    ) -> Result<(), ToolkitError> {
        let length = self.n_items();
        if position > length || removed > length - position {
            return Err(app_err(ErrorKind::InvalidText, "application: invalid name"));
        }
        Self::validate_entries(&entries, Some(self))?;
        let added = entries.len();
        let revision = self.revision() + 1;
        self.0.revision.set(revision);
        let retired: Vec<_> = self
            .0
            .entries
            .borrow_mut()
            .splice(position..position + removed, entries)
            .collect();
        drop(retired);
        self.0.changed.emit(&ApplicationMenuChange {
            model: self.clone(),
            revision,
            position,
            removed,
            added,
        });
        Ok(())
    }

    pub fn insert_entry(
        &self,
        position: usize,
        entry: ApplicationMenuEntry,
    ) -> Result<(), ToolkitError> {
        self.splice(position, 0, vec![entry])
    }

    pub fn append_entry(&self, entry: ApplicationMenuEntry) -> Result<(), ToolkitError> {
        self.splice(self.n_items(), 0, vec![entry])
    }

    pub fn remove_entry(&self, position: usize) -> Result<(), ToolkitError> {
        self.splice(position, 1, Vec::new())
    }

    crate::signal_methods! {
        pub connect connect_changed(&ApplicationMenuChange) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
    }

    pub(crate) fn create_menu(
        &self,
        environment: &MenuEnvironment,
    ) -> Result<crate::menu::Menu, ToolkitError> {
        crate::menu::Menu::new_from_model(environment, self).map_err(ToolkitError::from)
    }
}

/// GApplicationFlags with the gioenums.h bit values.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ApplicationFlags(u32);

impl ApplicationFlags {
    pub const NONE: Self = Self(0);
    pub const IS_SERVICE: Self = Self(1 << 0);
    pub const IS_LAUNCHER: Self = Self(1 << 1);
    pub const HANDLES_OPEN: Self = Self(1 << 2);
    pub const HANDLES_COMMAND_LINE: Self = Self(1 << 3);
    pub const SEND_ENVIRONMENT: Self = Self(1 << 4);
    pub const NON_UNIQUE: Self = Self(1 << 5);
    pub const CAN_OVERRIDE_APP_ID: Self = Self(1 << 6);
    pub const ALLOW_REPLACEMENT: Self = Self(1 << 7);
    pub const REPLACE: Self = Self(1 << 8);

    pub const fn from_bits(bits: u32) -> Self { Self(bits) }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
    pub const fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
}

fn application_id_is_valid(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_APPLICATION_ID_BYTES {
        return false;
    }
    let elements: Vec<&str> = id.split('.').collect();
    elements.len() >= 2
        && elements.iter().all(|el| {
            el.bytes().next().is_some_and(|b| !b.is_ascii_digit())
                && el.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ApplicationInhibitFlags(u32);

impl ApplicationInhibitFlags {
    pub const LOGOUT: Self = Self(1 << 0);
    pub const SWITCH: Self = Self(1 << 1);
    pub const SUSPEND: Self = Self(1 << 2);
    pub const IDLE: Self = Self(1 << 3);
    pub const ALL: Self = Self(Self::LOGOUT.0 | Self::SWITCH.0 | Self::SUSPEND.0 | Self::IDLE.0);

    pub const fn from_bits(bits: u32) -> Option<Self> {
        if bits & !Self::ALL.0 == 0 { Some(Self(bits)) } else { None }
    }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ApplicationSessionPolicy {
    #[default]
    Automatic,
    Desktop,
    Portal,
}

struct WindowEntry {
    id: u32,
    window: Window,
    destroyed: HandlerId,
    body: Option<Rc<ApplicationWindowInner>>,
}

struct AcceleratorBinding {
    action: DetailedActionName,
    texts: Vec<String>,
    keys: Vec<AcceleratorKey>,
    closures: Vec<AcceleratorClosure>,
}

#[doc(hidden)]
pub struct ApplicationInner {
    id: Option<String>,
    runtime: ApplicationRuntime,
    started: Cell<bool>,
    registered: Cell<bool>,
    flags: Cell<ApplicationFlags>,
    next_window: Cell<u32>,
    windows: RefCell<Vec<WindowEntry>>,
    parameter_actions: crate::action::WidgetActionGroup,
    accelerators: RefCell<BTreeMap<String, AcceleratorBinding>>,
    group: AcceleratorGroup,
    policy: AcceleratorPolicy,
    menus: MenuEnvironment,
    app_menu: RefCell<Option<ApplicationMenu>>,
    menubar: RefCell<Option<ApplicationMenu>>,
    added: Signal<Window>,
    removed: Signal<Window>,
    activate: Signal<()>,
    query_end: Signal<()>,
    changed: Signal<&'static str>,
    primary_changed: Signal<DetailedActionName>,
    session: RefCell<Option<ApplicationSessionClient>>,
    session_policy: Cell<ApplicationSessionPolicy>,
    register_session: Cell<bool>,
    screensaver_active: Cell<bool>,
    session_source: Cell<Option<crate::context::MainSourceId>>,
    main_loop: crate::context::MainLoop,
    quit_requested: Cell<bool>,
    error: RefCell<Option<ToolkitError>>,
    gtk_init: RefCell<Option<crate::toolkit_init::GtkInitialization>>,
}

impl Drop for ApplicationInner {
    fn drop(&mut self) {
        if let Some(source) = self.session_source.take() {
            self.main_loop.source_remove(source);
        }
        for entry in std::mem::take(self.windows.get_mut()) {
            entry.window.widget().disconnect_changed(entry.destroyed);
            let mut owners = self.runtime.0.owners.borrow_mut();
            if owners
                .get(&entry.window.owner_id())
                .is_some_and(|owner| std::ptr::eq(owner.as_ptr(), self))
            {
                owners.remove(&entry.window.owner_id());
            }
            drop(owners);
            let _ = entry.window.remove_accel_group(&self.group);
            entry.window.clear_application_inner(self);
        }
    }
}

#[derive(Clone)]
pub struct Application(Rc<ApplicationInner>);

crate::impl_rc_handle!(Application => ApplicationInner);
pub type WeakApplication = crate::handle::WeakHandle<Application>;

impl WeakApplication {
    pub(crate) fn same_weak(&self, other: &Self) -> bool { self.ptr_eq(other) }
    pub(crate) fn points_to(&self, inner: &ApplicationInner) -> bool {
        std::ptr::eq(self.as_weak().as_ptr(), inner)
    }
}

impl Application {
    pub fn new(id: Option<&str>, runtime: &ApplicationRuntime) -> Result<Self, ToolkitError> {
        Self::with_flags(id, ApplicationFlags::NONE, runtime)
    }

    pub fn with_flags(
        id: Option<&str>,
        flags: ApplicationFlags,
        runtime: &ApplicationRuntime,
    ) -> Result<Self, ToolkitError> {
        if id.is_some_and(|id| !application_id_is_valid(id)) {
            return Err(app_err(ErrorKind::InvalidText, "application: invalid name"));
        }
        let policy = AcceleratorPolicy::default();
        Ok(Self(Rc::new(ApplicationInner {
            id: id.map(str::to_owned),
            runtime: runtime.clone(),
            started: Cell::new(false),
            registered: Cell::new(false),
            flags: Cell::new(flags),
            next_window: Cell::new(0),
            windows: RefCell::default(),
            parameter_actions: crate::action::WidgetActionGroup::new(),
            accelerators: RefCell::default(),
            group: AcceleratorGroup::new(&policy),
            policy,
            menus: MenuEnvironment::default(),
            app_menu: RefCell::new(None),
            menubar: RefCell::new(None),
            added: Signal::new(),
            removed: Signal::new(),
            activate: Signal::new(),
            query_end: Signal::new(),
            changed: Signal::new(),
            primary_changed: Signal::new(),
            session: RefCell::new(None),
            session_policy: Cell::new(ApplicationSessionPolicy::Automatic),
            register_session: Cell::new(false),
            screensaver_active: Cell::new(false),
            session_source: Cell::new(None),
            main_loop: crate::context::MainLoop::new(runtime.0.context.clone()),
            quit_requested: Cell::new(false),
            error: RefCell::new(None),
            gtk_init: RefCell::new(None),
        })))
    }

    pub fn application_id(&self) -> Option<&str> { self.0.id.as_deref() }
    pub fn is_started(&self) -> bool { self.0.started.get() }
    pub fn is_registered(&self) -> bool { self.0.registered.get() }
    pub fn get_flags(&self) -> ApplicationFlags { self.0.flags.get() }
    pub fn get_register_session(&self) -> bool { self.0.register_session.get() }
    pub fn get_screensaver_active(&self) -> bool { self.0.screensaver_active.get() }
    pub fn main_loop(&self) -> crate::context::MainLoop { self.0.main_loop.clone() }
    pub fn quit_requested(&self) -> bool { self.0.quit_requested.get() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }
    pub fn action_group(&self) -> crate::action::WidgetActionGroup { self.0.parameter_actions.clone() }
    pub fn get_app_menu(&self) -> Option<ApplicationMenu> { self.0.app_menu.borrow().clone() }
    pub fn get_menubar(&self) -> Option<ApplicationMenu> { self.0.menubar.borrow().clone() }
    pub fn downgrade(&self) -> WeakApplication { crate::handle::RcHandle::downgrade(self) }
    pub fn same_application(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    pub fn set_flags(&self, flags: ApplicationFlags) -> Result<(), ToolkitError> {
        if self.is_registered() {
            return Err(app_err(ErrorKind::Stale, "application: stale operation"));
        }
        if self.0.flags.replace(flags) != flags {
            self.0.changed.emit(&"flags");
        }
        Ok(())
    }

    pub fn set_register_session(&self, register: bool) {
        self.0.register_session.set(register);
        self.0.changed.emit(&"register-session");
    }

    pub fn set_session_policy(
        &self,
        policy: ApplicationSessionPolicy,
    ) -> Result<(), ToolkitError> {
        if self.0.session.borrow().is_some() {
            return Err(app_err(ErrorKind::Stale, "application: stale operation"));
        }
        self.0.session_policy.set(policy);
        Ok(())
    }

    pub fn startup(&self) {
        if let Err(error) = self.register() {
            self.store_error(error);
        }
    }

    pub fn register(&self) -> Result<(), ToolkitError> {
        self.register_with_arguments(None)
    }

    fn register_with_arguments(
        &self,
        arguments: Option<&mut Vec<String>>,
    ) -> Result<(), ToolkitError> {
        if self.is_registered() {
            return Ok(());
        }
        self.0.registered.set(true);
        if !self.0.started.replace(true) {
            let mut empty = Vec::new();
            let args = arguments.unwrap_or(&mut empty);
            self.ensure_gtk_initialized(args);
            if let Some(events) = self.0.runtime.event_runtime() {
                events.install_display_tooltips();
            }
            if self.get_register_session() {
                if let Err(error) = self.start_session_monitor() {
                    self.store_error(error);
                }
            }
        }
        Ok(())
    }

    fn ensure_gtk_initialized(&self, arguments: &mut Vec<String>) {
        let init = crate::toolkit_init::GtkInitialization::new(&self.0.runtime);
        if self.0.gtk_init.borrow().is_none() {
            self.0.gtk_init.replace(Some(init.clone()));
        }
        if init.is_initialized() {
            return;
        }
        let _ = self.0.runtime.context().wait_future(
            init.init_check(arguments),
            crate::toolkit_init::GTK_DISPLAY_OPEN_TIMEOUT,
        );
    }

    pub fn activate(&self) -> Result<(), ToolkitError> {
        if !self.is_registered() {
            return Err(app_err(ErrorKind::InvalidArgument, "application: not started"));
        }
        if let Ok(startup_id) = std::env::var("DESKTOP_STARTUP_ID")
            && !startup_id.is_empty()
            && let Some(display) = self.0.runtime.display_manager().get_default_display()
            && let Err(err) = display.set_initial_startup_id(Some(&startup_id))
        {
            self.store_error(err);
        }
        self.0.activate.emit(&());
        Ok(())
    }

    pub fn quit(&self) {
        self.0.quit_requested.set(true);
        self.0.main_loop.main_quit();
    }

    pub fn run_main_loop(&self) -> Result<(), ToolkitError> {
        self.register()?;
        self.activate()?;
        if !self.quit_requested() {
            self.0
                .main_loop
                .main()
                .map_err(|err| app_fmt(ErrorKind::InvalidText, "application: context", err))?;
        }
        Ok(())
    }

    pub fn run(&self, arguments: &[String]) -> Result<i32, ToolkitError> {
        if arguments.iter().any(|arg| arg.contains('\0')) {
            return Err(app_err(ErrorKind::InvalidText, "application: invalid name"));
        }
        let mut remaining = arguments.to_vec();
        self.register_with_arguments(Some(&mut remaining))?;
        self.ensure_gtk_initialized(&mut remaining);
        self.activate()?;
        if !self.quit_requested() {
            self.0
                .main_loop
                .main()
                .map_err(|err| app_fmt(ErrorKind::InvalidText, "application: context", err))?;
        }
        Ok(0)
    }

    fn store_error(&self, error: ToolkitError) {
        drop(self.0.error.replace(Some(error)));
    }

    fn position_of(&self, window: &Window) -> Option<usize> {
        self.0
            .windows
            .borrow()
            .iter()
            .position(|entry| entry.window.owner_id() == window.owner_id())
    }

    pub fn add_window(&self, window: &Window) -> Result<(), ToolkitError> {
        if !self.is_started() {
            return Err(app_err(ErrorKind::InvalidArgument, "application: not started"));
        }
        if self.position_of(window).is_some() {
            return Ok(());
        }
        if let Some(previous) = window.get_application() {
            if !previous.same_application(self) {
                previous.remove_window(window)?;
            }
        }
        if window.get_application().is_some_and(|o| !o.same_application(self)) {
            return Err(app_err(ErrorKind::Stale, "application: stale operation"));
        }
        let id = self.0.next_window.get() + 1;
        self.0.next_window.set(id);
        let weak = Rc::downgrade(&self.0);
        let target = window.downgrade();
        let destroyed = window.widget().connect_changed(move |change| {
            if matches!(change, WidgetChange::Destroyed)
                && let (Some(inner), Some(window)) = (weak.upgrade(), target.upgrade())
            {
                let app = Application(inner);
                if let Err(error) = app.remove_window(&window) {
                    app.store_error(error);
                }
            }
        })?;
        let owner_id = window.owner_id();
        let body = self.0.runtime.0.bodies.borrow().get(&owner_id).and_then(Weak::upgrade);
        self.0.windows.borrow_mut().insert(
            0,
            WindowEntry { id, window: window.clone(), destroyed, body: body.clone() },
        );
        self.0.runtime.0.owners.borrow_mut().insert(owner_id, Rc::downgrade(&self.0));
        window.bind_application(self);
        if let Err(error) = window.add_accel_group(&self.0.group) {
            let _ = self.remove_window(window);
            return Err(error);
        }
        if let Some(body) = body {
            ApplicationWindow(body).update_menubar()?;
        }
        self.0.changed.emit(&"active-window");
        self.0.added.emit(window);
        Ok(())
    }

    pub fn remove_window(&self, window: &Window) -> Result<(), ToolkitError> {
        let Some(position) = self.position_of(window) else {
            return Ok(());
        };
        let entry = self.0.windows.borrow_mut().remove(position);
        let owner_id = window.owner_id();
        {
            let mut owners = self.0.runtime.0.owners.borrow_mut();
            if owners.get(&owner_id).is_some_and(|o| o.as_ptr() == Rc::as_ptr(&self.0)) {
                owners.remove(&owner_id);
            }
        }
        window.widget().disconnect_changed(entry.destroyed);
        if !window.widget().is_destroyed() {
            window.remove_accel_group(&self.0.group)?;
        }
        if self.position_of(window).is_none() {
            window.clear_application_if(&self.downgrade());
        }
        if position == 0 {
            self.0.changed.emit(&"active-window");
        }
        self.0.removed.emit(window);
        Ok(())
    }

    pub fn get_windows(&self) -> Vec<Window> {
        self.0.windows.borrow().iter().map(|e| e.window.clone()).collect()
    }

    pub fn get_active_window(&self) -> Option<Window> {
        self.0.windows.borrow().first().map(|e| e.window.clone())
    }

    pub fn get_window_by_id(&self, id: u32) -> Option<Window> {
        self.0.windows.borrow().iter().find(|e| e.id == id).map(|e| e.window.clone())
    }

    fn window_id(&self, window: &Window) -> u32 {
        self.position_of(window).map_or(0, |pos| self.0.windows.borrow()[pos].id)
    }

    fn activate_action(
        &self,
        action: &DetailedActionName,
        target: crate::accelerator::AcceleratorTargetId,
    ) -> bool {
        let window = self
            .0
            .windows
            .borrow()
            .iter()
            .find(|e| e.window.accelerator_target().id() == target)
            .map(|e| e.window.clone());
        let (Some(window), Some((prefix, name))) = (window, action.name.split_once('.')) else {
            return false;
        };
        let group = match window.widget().get_action_group(prefix) {
            Ok(Some(group)) => group,
            Ok(None) => return false,
            Err(error) => {
                self.store_error(app_fmt(ErrorKind::InvalidArgument, "application: widget", error));
                return false;
            }
        };
        let Some(info) = group.action_info(name).filter(|info| info.enabled) else {
            return false;
        };
        let target = action.target.as_deref().map(|t| t as &dyn std::any::Any);
        let result = if info.parameter.accepts(target) {
            group.activate(name, target)
        } else {
            Err(ToolkitError::new(ErrorDomain::Action, ErrorKind::InvalidArgument, "action: invalid target"))
        };
        if let Err(error) = result {
            self.store_error(app_fmt(ErrorKind::Io, "application: action", error));
        }
        true
    }

    fn accelerator_action(name: &str) -> Result<DetailedActionName, ToolkitError> {
        let action = crate::action::parse_detailed_action_name(name)
            .map_err(|err| app_fmt(ErrorKind::Io, "application: detailed action", err))?;
        validate_text(&action.name)?;
        if let Some(target) = &action.target {
            target
                .checked_type()
                .map_err(|err| app_fmt(ErrorKind::Io, "application: detailed action target", err))?;
        }
        Ok(action)
    }

    fn accelerator_action_key(action: &DetailedActionName) -> Result<String, ToolkitError> {
        action
            .normalized_key()
            .map_err(|err| app_fmt(ErrorKind::Io, "application: detailed action", err))
    }

    fn parse_accelerator(&self, accelerator: &str) -> Result<AcceleratorKey, ToolkitError> {
        let mut key = self.0.policy.parse(accelerator)?;
        key.keyval = crate::keysym::lower_keyval(key.keyval);
        if key.keyval == 0 {
            return Err(app_err(ErrorKind::InvalidText, "application: invalid name"));
        }
        Ok(key)
    }

    fn accelerators_changed(&self, action: &DetailedActionName) -> Result<(), ToolkitError> {
        self.0.primary_changed.emit(action);
        for window in self.get_windows() {
            if window.get_application().is_some_and(|o| o.same_application(self))
                && !window.widget().is_destroyed()
            {
                window.invalidate_application_accels()?;
            }
        }
        self.0.changed.emit(&"accelerators");
        Ok(())
    }

    pub fn set_accels_for_action(
        &self,
        name: &str,
        accelerators: &[String],
    ) -> Result<(), ToolkitError> {
        let action = Self::accelerator_action(name)?;
        let key_name = Self::accelerator_action_key(&action)?;
        let retired = self.0.accelerators.borrow_mut().remove(&key_name);
        if let Some(retired) = retired {
            for closure in retired.closures {
                self.0.group.disconnect(Some(&closure));
            }
        }
        if accelerators.is_empty() {
            return self.accelerators_changed(&action);
        }
        let keys = accelerators
            .iter()
            .map(|a| self.parse_accelerator(a))
            .collect::<Result<Vec<_>, _>>()?;
        let mut closures = Vec::new();
        for key in &keys {
            let weak = Rc::downgrade(&self.0);
            let action = action.clone();
            let closure = AcceleratorClosure::new(move |event| {
                weak.upgrade().is_some_and(|i| Application(i).activate_action(&action, event.target.id()))
            });
            if let Err(error) = self.0.group.connect(*key, AcceleratorFlags::VISIBLE, &closure) {
                for c in &closures {
                    self.0.group.disconnect(Some(c));
                }
                return Err(error);
            }
            closures.push(closure);
        }
        let texts = keys.iter().map(|k| self.0.policy.name(*k)).collect();
        self.0.accelerators.borrow_mut().insert(
            key_name,
            AcceleratorBinding { action: action.clone(), texts, keys, closures },
        );
        self.accelerators_changed(&action)
    }

    pub fn get_accels_for_action(&self, name: &str) -> Vec<String> {
        let Ok(action) = Self::accelerator_action(name) else { return Vec::new(); };
        let Ok(key_name) = Self::accelerator_action_key(&action) else { return Vec::new(); };
        self.0
            .accelerators
            .borrow()
            .get(&key_name)
            .map(|b| b.texts.clone())
            .unwrap_or_default()
    }

    crate::signal_methods! {
        pub(crate) connect connect_primary_accel_changed(&DetailedActionName) => [0.primary_changed];
        pub(crate) disconnect disconnect_primary_accel_changed => [0.primary_changed];
        pub connect connect_window_added(&Window) => [0.added];
        pub connect connect_window_removed(&Window) => [0.removed];
    }

    pub(crate) fn primary_accel_key(
        &self,
        name: &str,
        target: Option<&dyn std::any::Any>,
    ) -> Option<AcceleratorKey> {
        let value = target.and_then(|t| t.downcast_ref::<VariantValue>());
        if target.is_some() && value.is_none() {
            return None;
        }
        self.0.accelerators.borrow().values().find_map(|binding| {
            if binding.action.name != name {
                return None;
            }
            let matches = match (binding.action.target.as_deref(), value) {
                (None, None) => true,
                (Some(l), Some(r)) => l.text_equivalent(r),
                _ => false,
            };
            matches.then(|| binding.keys.first().copied()).flatten()
        })
    }

    fn set_menu_model(
        &self,
        slot: &RefCell<Option<ApplicationMenu>>,
        menu: Option<ApplicationMenu>,
        property: &'static str,
    ) -> Result<(), ToolkitError> {
        if !self.is_registered() {
            return Err(app_err(ErrorKind::InvalidArgument, "application: not started"));
        }
        let same = match (&menu, &*slot.borrow()) {
            (None, None) => true,
            (Some(next), Some(cur)) => next.shares_model_with(cur),
            _ => false,
        };
        if same {
            return Ok(());
        }
        drop(slot.replace(menu));
        let bodies: Vec<_> = self
            .0
            .windows
            .borrow()
            .iter()
            .filter_map(|e| e.body.clone())
            .collect();
        for body in bodies {
            ApplicationWindow(body).update_menubar()?;
        }
        self.0.changed.emit(&property);
        Ok(())
    }

    pub fn set_app_menu(&self, menu: Option<ApplicationMenu>) -> Result<(), ToolkitError> {
        self.set_menu_model(&self.0.app_menu, menu, "app-menu")
    }

    pub fn set_menubar(&self, menu: Option<ApplicationMenu>) -> Result<(), ToolkitError> {
        self.set_menu_model(&self.0.menubar, menu, "menubar")
    }

    fn app_menu_title(&self) -> String {
        self.0
            .runtime
            .display_manager()
            .program()
            .snapshot()
            .application_name
            .unwrap_or_else(|| DEFAULT_APP_MENU_TITLE.to_owned())
    }

    pub fn prefers_app_menu(&self) -> bool {
        if !self.is_started() {
            return false;
        }
        match self.0.runtime.app_menu_preference() {
            Ok(pref) => pref.unwrap_or(false),
            Err(error) => {
                self.store_error(app_fmt(ErrorKind::InvalidArgument, "application: settings", error));
                false
            }
        }
    }

    fn submit_session(&self, command: SessionCommand) -> Result<(), ToolkitError> {
        if !self.is_started() {
            return Err(app_err(ErrorKind::InvalidArgument, "application: not started"));
        }
        let mut session = self.0.session.borrow_mut();
        if session.is_none() {
            let app_id = self.application_id().unwrap_or("").to_owned();
            let client = ApplicationSessionClient::new(app_id, self.0.session_policy.get())
                .map_err(|err| app_fmt(ErrorKind::Io, "application: session", err))?;
            *session = Some(client);
        }
        session
            .as_ref()
            .expect("session client created")
            .submit(command)
            .map_err(|err| app_fmt(ErrorKind::Io, "application: session", err))
    }

    fn start_session_monitor(&self) -> Result<(), ToolkitError> {
        let startup_id = std::env::var("DESKTOP_AUTOSTART_ID").unwrap_or_default();
        let weak = self.downgrade();
        let source = self
            .0
            .main_loop
            .timeout_add(APPLICATION_SESSION_UI_POLL_MS, move || {
                let Some(app) = weak.upgrade() else { return false; };
                let running = app.dispatch_session_events();
                if !running {
                    app.0.session_source.set(None);
                }
                running
            })
            .map_err(|err| app_fmt(ErrorKind::InvalidText, "application: context", err))?;
        self.0.session_source.set(Some(source));
        if let Err(error) = self.submit_session(SessionCommand::Register { startup_id }) {
            self.0.session_source.set(None);
            self.0.main_loop.source_remove(source);
            return Err(error);
        }
        Ok(())
    }

    fn dispatch_session_events(&self) -> bool {
        let Some(events) = self.0.session.borrow().as_ref().map(|s| s.events.clone()) else {
            return false;
        };
        let (pending, closed) = events.drain();
        for event in pending {
            let command = match event {
                SessionEvent::Screensaver(active) => {
                    if self.0.screensaver_active.replace(active) != active {
                        self.0.changed.emit(&"screensaver-active");
                    }
                    None
                }
                SessionEvent::QueryEnd(id) => {
                    self.0.query_end.emit(&());
                    Some(SessionCommand::AnswerQuery { id })
                }
                SessionEvent::EndSession(respond) => {
                    Some(SessionCommand::FinishSession { respond })
                }
                SessionEvent::CancelQueries => Some(SessionCommand::CancelQueries),
                SessionEvent::Quit => {
                    self.quit();
                    None
                }
                SessionEvent::Failure(error) => {
                    self.store_error(app_fmt(ErrorKind::Io, "application: session", error));
                    None
                }
            };
            let finishing = matches!(command, Some(SessionCommand::FinishSession { .. }));
            if let Some(Err(error)) = command.map(|cmd| self.submit_session(cmd)) {
                self.store_error(error);
                if finishing {
                    self.quit();
                }
            }
            if self.quit_requested() {
                return false;
            }
        }
        !closed
    }

    pub fn connect_activate(&self, callback: impl Fn(&()) + 'static) -> HandlerId {
        self.0.activate.connect(callback)
    }

    pub fn connect_query_end(&self, callback: impl Fn(&()) + 'static) -> HandlerId {
        self.0.query_end.connect(callback)
    }

    pub fn connect_changed(&self, callback: impl Fn(&&'static str) + 'static) -> HandlerId {
        self.0.changed.connect(callback)
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.added.disconnect(id)
            || self.0.removed.disconnect(id)
            || self.0.activate.disconnect(id)
            || self.0.query_end.disconnect(id)
            || self.0.changed.disconnect(id)
    }
}

// ---------------------------------------------------------------------------
// Desktop Session Monitor Worker (GNOME / Xfce / Portal D-Bus)
// ---------------------------------------------------------------------------

const APPLICATION_SESSION_OBSERVATION_INTERVAL: std::time::Duration =
    std::time::Duration::from_millis(250);
const APPLICATION_SESSION_UI_POLL_MS: u64 = 100;
const SESSION_DAEMON: &str = "org.freedesktop.DBus";
const SESSION_DAEMON_PATH: &str = "/org/freedesktop/DBus";
const SESSION_START_SUCCESS: u32 = 1;
const SESSION_START_ALREADY_RUNNING: u32 = 2;
const SESSION_GNOME_NAME: &str = "org.gnome.SessionManager";
const SESSION_GNOME_PATH: &str = "/org/gnome/SessionManager";
const SESSION_XFCE_NAME: &str = "org.xfce.SessionManager";
const SESSION_XFCE_PATH: &str = "/org/xfce/SessionManager";
const SESSION_XFCE_INTERFACE: &str = "org.xfce.Session.Manager";
const SESSION_PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const SESSION_PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SESSION_PORTAL_INTERFACE: &str = "org.freedesktop.portal.Inhibit";
const SESSION_FLATPAK_INFO: &str = "flatpak-info";
const SESSION_GNOME_CLIENT_INTERFACE: &str = "org.gnome.SessionManager.ClientPrivate";
const SESSION_XFCE_CLIENT_INTERFACE: &str = "org.xfce.Session.Client";
const SESSION_SCREENSAVER_NAME: &str = "org.gnome.ScreenSaver";
const SESSION_SCREENSAVER_PATH: &str = "/org/gnome/ScreenSaver";
const SESSION_SCREENSAVER_INTERFACE: &str = "org.gnome.ScreenSaver";
const SESSION_MONITOR_TOKEN: &str = "hex_monitor";
const SESSION_PORTAL_QUERY_END: u32 = 2;
const SESSION_PORTAL_ENDING: u32 = 3;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

enum SessionCommand {
    Register { startup_id: String },
    AnswerQuery { id: u64 },
    FinishSession { respond: bool },
    CancelQueries,
}

#[derive(Debug)]
enum SessionEvent {
    Screensaver(bool),
    QueryEnd(u64),
    EndSession(bool),
    CancelQueries,
    Quit,
    Failure(ToolkitError),
}

#[derive(Default)]
struct SessionEventsState {
    pending: VecDeque<SessionEvent>,
    closed: bool,
}

#[derive(Default)]
struct SessionEvents(Mutex<SessionEventsState>);

impl SessionEvents {
    fn push(&self, event: SessionEvent) {
        let mut state = lock(&self.0);
        if !state.closed {
            state.pending.push_back(event);
        }
    }

    fn drain(&self) -> (Vec<SessionEvent>, bool) {
        let mut state = lock(&self.0);
        (state.pending.drain(..).collect(), state.closed)
    }
}

struct SessionEventsExit(Arc<SessionEvents>);
impl Drop for SessionEventsExit {
    fn drop(&mut self) { lock(&self.0.0).closed = true; }
}

struct ApplicationSessionClient {
    shutdown: Arc<std::sync::atomic::AtomicBool>,
    events: Arc<SessionEvents>,
    sender: mpsc::Sender<SessionCommand>,
}

impl ApplicationSessionClient {
    fn new(
        application_id: String,
        policy: ApplicationSessionPolicy,
    ) -> Result<Self, ToolkitError> {
        use std::sync::atomic::Ordering;
        let (sender, receiver) = mpsc::channel();
        let events = Arc::new(SessionEvents::default());
        let shutdown = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut worker = SessionWorker {
            application_id,
            policy,
            endpoint: None,
            events: events.clone(),
            monitor: None,
            queries: BTreeMap::new(),
            next_query: 1,
        };
        let stopped = shutdown.clone();
        std::thread::Builder::new()
            .name("hex-application-session".to_owned())
            .spawn(move || {
                let _exit = SessionEventsExit(worker.events.clone());
                while !stopped.load(Ordering::Acquire) {
                    if let Err(error) = worker.poll_monitor() {
                        worker.events.push(SessionEvent::Failure(error));
                        break;
                    }
                    match receiver.recv_timeout(APPLICATION_SESSION_OBSERVATION_INTERVAL) {
                        Ok(_) if stopped.load(Ordering::Acquire) => break,
                        Ok(command) => worker.execute(&command),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|err| app_fmt(ErrorKind::Io, "application session: thread spawn", err))?;
        Ok(Self { sender, shutdown, events })
    }

    fn submit(&self, command: SessionCommand) -> Result<(), ToolkitError> {
        self.sender
            .send(command)
            .map_err(|_| app_err(ErrorKind::Unavailable, "application session: closed"))
    }
}

impl Drop for ApplicationSessionClient {
    fn drop(&mut self) {
        self.shutdown.store(true, std::sync::atomic::Ordering::Release);
    }
}

struct SessionEndpoint {
    connection: DesktopBusConnection,
    owner: String,
    service: &'static str,
    path: &'static str,
    interface: &'static str,
    portal: bool,
}

impl SessionEndpoint {
    fn check_owner(&mut self) -> Result<(), ToolkitError> {
        let observed = self.connection.get_name_owner(self.service)?;
        if observed != self.owner {
            return Err(ToolkitError::message(
                ErrorDomain::Io,
                ErrorKind::InvalidArgument,
                format!("application session: owner changed (expected={:?}, observed={:?})", self.owner, observed),
            ));
        }
        Ok(())
    }

    fn call_at(
        &mut self,
        path: &str,
        interface: &str,
        member: &str,
        body: Vec<V>,
    ) -> Result<BusMessage, ToolkitError> {
        self.check_owner()?;
        session_return(self.connection.call(&self.owner, path, interface, member, body)?)
    }

    fn call(&mut self, member: &str, body: Vec<V>) -> Result<BusMessage, ToolkitError> {
        self.call_at(self.path, self.interface, member, body)
    }

    fn call_empty(
        &mut self,
        path: &str,
        interface: &str,
        member: &str,
        body: Vec<V>,
        what: &'static str,
    ) -> Result<(), ToolkitError> {
        let reply = self.call_at(path, interface, member, body)?;
        if reply.body.is_empty() {
            Ok(())
        } else {
            Err(app_fmt(ErrorKind::InvalidArgument, "application session: invalid reply", what))
        }
    }
}

fn session_return(message: BusMessage) -> Result<BusMessage, ToolkitError> {
    match message.kind {
        BusMessageKind::MethodReturn => Ok(message),
        BusMessageKind::Error => Err(crate::desktop_bus::remote_bus_error(message)),
        _ => Err(app_err(ErrorKind::InvalidArgument, "method return required")),
    }
}

fn portal_options(key: &str, value: &str) -> V {
    V::Array {
        element_signature: "{sv}".to_owned(),
        values: vec![V::DictEntry(
            Box::new(V::String(key.to_owned())),
            Box::new(V::Variant(Box::new(V::String(value.to_owned())))),
        )],
    }
}

fn session_service_owner(
    connection: &mut DesktopBusConnection,
    name: &str,
    activate: bool,
) -> Result<Option<String>, ToolkitError> {
    let absent = |error: &ToolkitError| {
        const MISSING: [&str; 2] = [
            "org.freedesktop.DBus.Error.NameHasNoOwner",
            "org.freedesktop.DBus.Error.ServiceUnknown",
        ];
        error.dbus_remote_error().is_some_and(|m| {
            m.sender.as_deref() == Some(SESSION_DAEMON)
                && m.error_name.as_deref().is_some_and(|n| MISSING.contains(&n))
        })
    };
    match connection.get_name_owner(name) {
        Ok(owner) => return Ok(Some(owner)),
        Err(error) if absent(&error) && !activate => return Ok(None),
        Err(error) if absent(&error) => {}
        Err(error) => return Err(error),
    }
    let body = vec![V::String(name.to_owned()), V::U32(0)];
    let raw = match connection.call(
        SESSION_DAEMON,
        SESSION_DAEMON_PATH,
        SESSION_DAEMON,
        "StartServiceByName",
        body,
    ) {
        Ok(raw) => raw,
        Err(error) if absent(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let reply = session_return(raw)?;
    if !matches!(
        reply.body.as_slice(),
        [V::U32(SESSION_START_SUCCESS | SESSION_START_ALREADY_RUNNING)]
    ) {
        return Err(app_err(ErrorKind::InvalidArgument, "service activation result"));
    }
    Ok(Some(connection.get_name_owner(name)?))
}

#[derive(Clone)]
enum SessionMonitor {
    Native {
        client: Option<String>,
        interface: &'static str,
        screensaver_owner: Option<String>,
    },
    Portal {
        session: String,
        state: u32,
    },
}

enum SessionQuery {
    Native { client: String, interface: &'static str },
    Portal(String),
}

struct SessionWorker {
    application_id: String,
    policy: ApplicationSessionPolicy,
    endpoint: Option<SessionEndpoint>,
    events: Arc<SessionEvents>,
    monitor: Option<SessionMonitor>,
    queries: BTreeMap<u64, SessionQuery>,
    next_query: u64,
}

impl SessionWorker {
    fn connect(&mut self) -> Result<&mut SessionEndpoint, ToolkitError> {
        if self.endpoint.is_none() {
            let mut connection = DesktopBusConnection::connect_session()?;
            let use_portal = std::env::var_os("GTK_USE_PORTAL")
                .is_some_and(|v| v.to_string_lossy().starts_with('1'));
            let flatpak = std::env::var_os("XDG_RUNTIME_DIR")
                .is_some_and(|d| std::path::PathBuf::from(d).join(SESSION_FLATPAK_INFO).exists());
            let forced_portal = self.policy == ApplicationSessionPolicy::Portal
                || (self.policy == ApplicationSessionPolicy::Automatic && (use_portal || flatpak));
            let candidates = [
                (SESSION_GNOME_NAME, SESSION_GNOME_PATH, SESSION_GNOME_NAME, false),
                (SESSION_XFCE_NAME, SESSION_XFCE_PATH, SESSION_XFCE_INTERFACE, false),
                (SESSION_PORTAL_NAME, SESSION_PORTAL_PATH, SESSION_PORTAL_INTERFACE, true),
            ];
            for (service, path, interface, portal) in candidates {
                if forced_portal && !portal {
                    continue;
                }
                if let Some(owner) = session_service_owner(&mut connection, service, portal)? {
                    self.endpoint = Some(SessionEndpoint {
                        connection,
                        owner,
                        service,
                        path,
                        interface,
                        portal,
                    });
                    break;
                }
            }
            if self.endpoint.is_none() {
                return Err(app_err(ErrorKind::Unavailable, "application session: no backend"));
            }
        }
        Ok(self.endpoint.as_mut().expect("connected session endpoint"))
    }

    fn execute(&mut self, command: &SessionCommand) {
        let failure = match command {
            SessionCommand::Register { startup_id } => {
                let result = self.register_monitor(startup_id);
                if result.is_err() {
                    self.monitor = None;
                    self.endpoint = None;
                    self.queries.clear();
                }
                result.err()
            }
            SessionCommand::AnswerQuery { id } => self.answer_query(*id).err(),
            SessionCommand::FinishSession { respond } => {
                self.finish_native_session(*respond);
                None
            }
            SessionCommand::CancelQueries => {
                self.queries.clear();
                None
            }
        };
        if let Some(error) = failure {
            self.events.push(SessionEvent::Failure(error));
        }
    }

    fn register_monitor(&mut self, startup_id: &str) -> Result<(), ToolkitError> {
        if self.monitor.is_some() {
            return Ok(());
        }
        if self.connect()?.portal {
            self.register_portal_monitor()?;
        } else {
            self.register_native_client(startup_id)?;
        }
        self.process_pending_session_messages()
    }

    fn register_portal_monitor(&mut self) -> Result<(), ToolkitError> {
        let endpoint = self.endpoint.as_mut().expect("connected session endpoint");
        let sender = endpoint.connection.unique_name().trim_start_matches(':').replace('.', "_");
        let session =
            format!("/org/freedesktop/portal/desktop/session/{sender}/{SESSION_MONITOR_TOKEN}");
        endpoint.connection.add_match(&format!(
            "type='signal',sender='{}',path='{SESSION_PORTAL_PATH}',\
             interface='{SESSION_PORTAL_INTERFACE}',member='StateChanged'",
            endpoint.owner
        ))?;
        self.monitor = Some(SessionMonitor::Portal { session, state: 0 });
        let options = portal_options("session_handle_token", SESSION_MONITOR_TOKEN);
        let reply = endpoint.call("CreateMonitor", vec![V::String(String::new()), options])?;
        if !matches!(reply.body.as_slice(), [V::ObjectPath(p)] if p != "/") {
            return Err(app_err(ErrorKind::InvalidArgument, "portal monitor request"));
        }
        Ok(())
    }

    fn register_native_client(&mut self, startup_id: &str) -> Result<(), ToolkitError> {
        let endpoint = self.endpoint.as_mut().expect("connected session endpoint");
        let interface = if endpoint.service == SESSION_GNOME_NAME {
            SESSION_GNOME_CLIENT_INTERFACE
        } else {
            SESSION_XFCE_CLIENT_INTERFACE
        };
        let screensaver_owner =
            session_service_owner(&mut endpoint.connection, SESSION_SCREENSAVER_NAME, false)
                .unwrap_or_else(|error| {
                    self.events.push(SessionEvent::Failure(error));
                    None
                });
        self.monitor = Some(SessionMonitor::Native {
            client: None,
            interface,
            screensaver_owner: screensaver_owner.clone(),
        });
        if let Some(owner) = screensaver_owner {
            self.observe_screensaver(&owner)?;
        }
        let app_id = self.application_id.clone();
        let endpoint = self.endpoint.as_mut().expect("connected session endpoint");
        endpoint.connection.add_match(&format!(
            "type='signal',sender='{}',interface='{interface}'",
            endpoint.owner
        ))?;
        let reply = endpoint.call(
            "RegisterClient",
            vec![V::String(app_id), V::String(startup_id.to_owned())],
        )?;
        let client = match reply.body.as_slice() {
            [V::ObjectPath(c)] if c != "/" => c.clone(),
            _ => return Err(app_err(ErrorKind::InvalidArgument, "registered session client")),
        };
        if let Some(SessionMonitor::Native { client: slot, .. }) = &mut self.monitor {
            *slot = Some(client);
        }
        Ok(())
    }

    fn observe_screensaver(&mut self, owner: &str) -> Result<(), ToolkitError> {
        let conn = &mut self.endpoint.as_mut().expect("connected session endpoint").connection;
        conn.add_match(&format!(
            "type='signal',sender='{owner}',path='{SESSION_SCREENSAVER_PATH}',\
             interface='{SESSION_SCREENSAVER_INTERFACE}',member='ActiveChanged'"
        ))?;
        let reply = conn
            .call(owner, SESSION_SCREENSAVER_PATH, SESSION_SCREENSAVER_INTERFACE, "GetActive", Vec::new())
            .and_then(session_return);
        let active = match reply {
            Ok(r) => match r.body.as_slice() {
                [V::Bool(active)] => Some(*active),
                _ => {
                    self.events.push(SessionEvent::Failure(app_err(
                        ErrorKind::InvalidArgument,
                        "initial screensaver state",
                    )));
                    None
                }
            },
            Err(error) => {
                self.events.push(SessionEvent::Failure(error));
                return Ok(());
            }
        };
        self.process_pending_session_messages()?;
        if let Some(active) = active {
            self.events.push(SessionEvent::Screensaver(active));
        }
        Ok(())
    }

    fn process_pending_session_messages(&mut self) -> Result<(), ToolkitError> {
        let messages = self.endpoint.as_mut().map(|ep| ep.connection.take_pending());
        for message in messages.unwrap_or_default() {
            self.session_message(message)?;
        }
        Ok(())
    }

    fn poll_monitor(&mut self) -> Result<(), ToolkitError> {
        if self.monitor.is_none() {
            return Ok(());
        }
        self.process_pending_session_messages()?;
        while let Some(message) = self
            .endpoint
            .as_mut()
            .expect("connected monitor")
            .connection
            .receive(std::time::Duration::ZERO)?
        {
            self.session_message(message)?;
        }
        Ok(())
    }

    fn post_query_end(&mut self, query: SessionQuery) {
        let id = self.next_query;
        self.next_query += 1;
        self.queries.insert(id, query);
        self.events.push(SessionEvent::QueryEnd(id));
    }

    fn answer_query(&mut self, id: u64) -> Result<(), ToolkitError> {
        let Some(query) = self.queries.remove(&id) else { return Ok(()); };
        let ep = self
            .endpoint
            .as_mut()
            .ok_or_else(|| app_err(ErrorKind::Unavailable, "application session: closed"))?;
        match query {
            SessionQuery::Native { client, interface } => ep.call_empty(
                &client,
                interface,
                "EndSessionResponse",
                vec![V::Bool(true), V::String(String::new())],
                "query-end response",
            ),
            SessionQuery::Portal(session) => {
                let (path, interface) = (ep.path, ep.interface);
                ep.call_empty(
                    path,
                    interface,
                    "QueryEndResponse",
                    vec![V::ObjectPath(session)],
                    "query-end response",
                )
            }
        }
    }

    fn finish_native_session(&mut self, respond: bool) {
        let Some(SessionMonitor::Native { client: Some(client), interface, .. }) =
            self.monitor.clone()
        else {
            return;
        };
        self.queries.clear();
        if let Some(ep) = &mut self.endpoint {
            if respond {
                if let Err(err) = ep.call_empty(
                    &client,
                    interface,
                    "EndSessionResponse",
                    vec![V::Bool(true), V::String(String::new())],
                    "end-session response",
                ) {
                    self.events.push(SessionEvent::Failure(err));
                }
            }
            let (path, mgr) = (ep.path, ep.interface);
            if let Err(err) = ep.call_empty(
                path,
                mgr,
                "UnregisterClient",
                vec![V::ObjectPath(client)],
                "unregister client response",
            ) {
                self.events.push(SessionEvent::Failure(err));
            }
        }
        if let Some(SessionMonitor::Native { client, .. }) = &mut self.monitor {
            *client = None;
        }
        self.events.push(SessionEvent::Quit);
    }

    fn session_message(&mut self, message: BusMessage) -> Result<(), ToolkitError> {
        if message.kind != BusMessageKind::Signal {
            return Ok(());
        }
        let (Some(ep), Some(monitor)) = (&self.endpoint, self.monitor.clone()) else {
            return Ok(());
        };
        let manager_signal = message.sender.as_deref() == Some(ep.owner.as_str());
        match monitor {
            SessionMonitor::Native { client, interface, screensaver_owner } => {
                if screensaver_owner.is_some()
                    && message.sender == screensaver_owner
                    && message.path.as_deref() == Some(SESSION_SCREENSAVER_PATH)
                    && message.interface.as_deref() == Some(SESSION_SCREENSAVER_INTERFACE)
                    && message.member.as_deref() == Some("ActiveChanged")
                {
                    let [V::Bool(active)] = message.body.as_slice() else {
                        return Err(app_err(ErrorKind::InvalidArgument, "screensaver signal"));
                    };
                    let expected = screensaver_owner.unwrap_or_default();
                    let observed = self
                        .endpoint
                        .as_mut()
                        .expect("connected screensaver")
                        .connection
                        .get_name_owner(SESSION_SCREENSAVER_NAME)?;
                    if observed != expected {
                        return Err(ToolkitError::message(
                            ErrorDomain::Io,
                            ErrorKind::InvalidArgument,
                            format!("application session: owner changed (expected={expected:?}, observed={observed:?})"),
                        ));
                    }
                    self.events.push(SessionEvent::Screensaver(*active));
                    return Ok(());
                }
                let Some(client) = client else { return Ok(()); };
                if !manager_signal
                    || message.path.as_deref() != Some(client.as_str())
                    || message.interface.as_deref() != Some(interface)
                {
                    return Ok(());
                }
                self.endpoint.as_mut().expect("connected session endpoint").check_owner()?;
                let one_u32 = matches!(message.body.as_slice(), [V::U32(_)]);
                let empty = message.body.is_empty();
                match message.member.as_deref() {
                    Some("QueryEndSession") if one_u32 => {
                        self.post_query_end(SessionQuery::Native { client, interface });
                    }
                    Some("CancelEndSession") if empty => {
                        self.events.push(SessionEvent::CancelQueries);
                    }
                    Some("EndSession") if one_u32 => {
                        self.events.push(SessionEvent::EndSession(true));
                    }
                    Some("Stop") if empty => self.events.push(SessionEvent::EndSession(false)),
                    _ => {}
                }
                Ok(())
            }
            SessionMonitor::Portal { session, state } => {
                if !manager_signal
                    || message.path.as_deref() != Some(SESSION_PORTAL_PATH)
                    || message.interface.as_deref() != Some(SESSION_PORTAL_INTERFACE)
                    || message.member.as_deref() != Some("StateChanged")
                {
                    return Ok(());
                }
                self.portal_state_changed(&message, session, state)
            }
        }
    }

    fn portal_state_changed(
        &mut self,
        message: &BusMessage,
        session: String,
        state: u32,
    ) -> Result<(), ToolkitError> {
        let [V::ObjectPath(observed), V::Array { element_signature, values }] =
            message.body.as_slice()
        else {
            return Err(app_err(ErrorKind::InvalidArgument, "portal session state"));
        };
        if observed != &session {
            return Ok(());
        }
        self.endpoint.as_mut().expect("connected portal monitor").check_owner()?;
        if element_signature != "{sv}" {
            return Err(app_err(ErrorKind::InvalidArgument, "portal state dictionary"));
        }
        let field = |name: &str| {
            values.iter().find_map(|v| match v {
                V::DictEntry(k, val) if matches!(k.as_ref(), V::String(s) if s == name) => {
                    match val.as_ref() {
                        V::Variant(inner) => Some(inner.as_ref()),
                        _ => None,
                    }
                }
                _ => None,
            })
        };
        if let Some(V::Bool(active)) = field("screensaver-active") {
            self.events.push(SessionEvent::Screensaver(*active));
        }
        let next_state = match field("session-state") {
            Some(V::U32(value)) => *value,
            _ => 0,
        };
        if state == next_state {
            return Ok(());
        }
        if let Some(SessionMonitor::Portal { state, .. }) = &mut self.monitor {
            *state = next_state;
        }
        match next_state {
            SESSION_PORTAL_QUERY_END => self.post_query_end(SessionQuery::Portal(session)),
            SESSION_PORTAL_ENDING => self.events.push(SessionEvent::Quit),
            _ => {}
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// ApplicationWindow
// ---------------------------------------------------------------------------

struct ApplicationWindowInner {
    runtime: ApplicationRuntime,
    window: Window,
    root: WidgetBox,
    content: Alignment,
    menu: Alignment,
    show_menubar: Cell<bool>,
    parameter_actions: crate::action::WidgetActionGroup,
    settings_watch: RefCell<Option<(crate::settings::Settings, HandlerId)>>,
}

impl Drop for ApplicationWindowInner {
    fn drop(&mut self) {
        if let Some((settings, handler)) = self.settings_watch.get_mut().take() {
            settings.disconnect(handler);
        }
    }
}

#[derive(Clone)]
pub struct ApplicationWindow(Rc<ApplicationWindowInner>);

impl WidgetObject for ApplicationWindow {
    fn widget_state(&self) -> WidgetState { self.window().widget() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.window().forall_children() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.window().show_all_children() }
}

impl ApplicationWindow {
    pub fn new(application: &Application) -> Result<Self, ToolkitError> {
        if !application.is_started() {
            return Err(app_err(ErrorKind::InvalidArgument, "application: not started"));
        }
        let runtime = &application.0.runtime;
        let window = Window::with_environment(&runtime.window_environment())?;
        window.widget().set_constructed_type("GtkApplicationWindow", "window");
        let root = WidgetBox::new(BoxOrientation::Vertical, APPLICATION_MENU_SPACING);
        let content = Alignment::new(0.0, 0.0, 1.0, 1.0)?;
        let menu = Alignment::new(0.0, 0.0, 1.0, 0.0)?;
        root.add(OwnedWidget::new(menu.clone()))?;
        root.pack_start(OwnedWidget::new(content.clone()), true, true, 0)?;
        window.set_child(Some(&OwnedWidget::new(root.clone())))?;
        let body = Self(Rc::new(ApplicationWindowInner {
            runtime: runtime.clone(),
            window,
            root,
            content,
            menu,
            show_menubar: Cell::new(true),
            parameter_actions: crate::action::WidgetActionGroup::new(),
            settings_watch: RefCell::new(None),
        }));
        if let Some(settings) = body.menu_settings()? {
            let weak = Rc::downgrade(&body.0);
            let handler = settings.connect_changed(move |change| {
                if (change.name == SHELL_SHOWS_APP_MENU || change.name == SHELL_SHOWS_MENUBAR)
                    && let Some(owner) = weak.upgrade().map(ApplicationWindow)
                {
                    let _ = owner.update_menubar();
                }
            });
            body.0.settings_watch.replace(Some((settings, handler)));
        }
        {
            let mut bodies = runtime.0.bodies.borrow_mut();
            bodies.retain(|_, b| b.strong_count() != 0);
            bodies.insert(body.window().owner_id(), Rc::downgrade(&body.0));
        }
        body.window().widget().insert_action_group("win", Some(body.0.parameter_actions.clone()))?;
        application.add_window(&body.window())?;
        body.update_menubar()?;
        Ok(body)
    }

    pub fn application(&self) -> Option<Application> {
        self.0
            .runtime
            .0
            .owners
            .borrow()
            .get(&self.window().owner_id())
            .and_then(Weak::upgrade)
            .map(Application)
    }

    pub fn window(&self) -> Window { self.0.window.clone() }
    pub fn content(&self) -> Alignment { self.0.content.clone() }
    pub fn root(&self) -> WidgetBox { self.0.root.clone() }
    pub fn get_show_menubar(&self) -> bool { self.0.show_menubar.get() }
    pub fn action_group(&self) -> crate::action::WidgetActionGroup { self.0.parameter_actions.clone() }

    pub fn get_id(&self) -> u32 {
        self.application().map_or(0, |app| app.window_id(&self.window()))
    }

    pub fn set_show_menubar(&self, show: bool) -> Result<(), ToolkitError> {
        self.window().widget().ensure_live()?;
        if self.0.show_menubar.replace(show) != show {
            self.update_menubar()?;
        }
        Ok(())
    }

    fn menu_settings(&self) -> Result<Option<crate::settings::Settings>, ToolkitError> {
        if let Some(settings) = self.window().widget().bound_settings()? {
            return Ok(Some(settings));
        }
        Ok(self.0.runtime.display_manager().get_default_settings().ok().flatten())
    }

    fn shell_setting(&self, name: &str) -> Result<bool, ToolkitError> {
        let Some(settings) = self.menu_settings()? else { return Ok(false); };
        Ok(matches!(settings.get(name), Ok(crate::settings::SettingValue::Boolean(true))))
    }

    fn update_menubar(&self) -> Result<(), ToolkitError> {
        let Some(application) = self.application() else { return Ok(()); };
        let mut sections = Vec::new();
        let app_menu_elsewhere =
            self.shell_setting(SHELL_SHOWS_APP_MENU)? || self.window().titlebar_shows_app_menu();
        if !app_menu_elsewhere
            && let Some(app_menu) = application.get_app_menu()
        {
            let title = ApplicationMenuItem {
                label: application.app_menu_title(),
                submenu: Some(app_menu),
            };
            sections.push(ApplicationMenuEntry::Section {
                label: None,
                model: ApplicationMenu::new(None, vec![title])?,
            });
        }
        if !self.shell_setting(SHELL_SHOWS_MENUBAR)?
            && let Some(menubar) = application.get_menubar()
        {
            sections.push(ApplicationMenuEntry::Section { label: None, model: menubar });
        }
        if !self.get_show_menubar() || sections.is_empty() {
            self.0.menu.set_child(None)?;
            self.0.menu.widget().set_visible(false)?;
            return Ok(());
        }
        let combined = ApplicationMenu::from_entries(None, sections)?;
        let menubar = crate::menu::MenuBar::new_from_model(&application.0.menus, &combined)?;
        menubar.widget().show_all()?;
        self.0.menu.set_child(Some(OwnedWidget::new(menubar.clone())))?;
        self.0.menu.widget().set_visible(true)?;
        menubar.shell().refresh_model_actions()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn application_run_auto_initializes_gtk_even_without_display() {
        let manager = crate::gdk_desktop::GdkNativeDisplayManager::new();
        manager.program().set_allowed_backends("none").unwrap();
        let runtime = ApplicationRuntime::with_display_manager(&manager);
        let app = Application::new(None, &runtime).unwrap();

        let activated = Rc::new(Cell::new(false));
        let initialized_during_activate = Rc::new(Cell::new(false));
        let app_clone = app.clone();
        let runtime_clone = runtime.clone();
        let activated_clone = activated.clone();
        let init_flag = initialized_during_activate.clone();
        app.connect_activate(move |_| {
            activated_clone.set(true);
            init_flag.set(
                crate::toolkit_init::GtkInitialization::new(&runtime_clone).is_initialized(),
            );
            app_clone.quit();
        });

        let status = app.run(&["hextk-test-app".to_owned()]).unwrap();
        assert_eq!(status, 0);
        assert!(activated.get());
        assert!(initialized_during_activate.get());
        assert!(crate::toolkit_init::GtkInitialization::new(&runtime).is_initialized());
    }

    #[test]
    fn application_run_reuses_existing_gtk_initialization() {
        let manager = crate::gdk_desktop::GdkNativeDisplayManager::new();
        manager.program().set_allowed_backends("none").unwrap();
        let runtime = ApplicationRuntime::with_display_manager(&manager);
        let init = crate::toolkit_init::GtkInitialization::new(&runtime);
        let mut args = vec!["hextk-preinit".to_owned()];
        let parsed = runtime
            .context()
            .wait_future(init.parse_args(&mut args), std::time::Duration::from_secs(5))
            .unwrap();
        assert!(parsed);
        assert!(init.is_initialized());

        let app = Application::new(None, &runtime).unwrap();
        let app_clone = app.clone();
        app.connect_activate(move |_| {
            app_clone.quit();
        });
        let status = app.run(&["hextk-preinit".to_owned()]).unwrap();
        assert_eq!(status, 0);
        assert!(init.is_initialized());
    }
}
