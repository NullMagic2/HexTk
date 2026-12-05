//! Module: hex_toolkit.apps.xfce_session
//! Purpose: Host native desktop components on HexTk's shared exact-scale window foundation.
//! Created: 2026-11-26
//! Architecture: One caller-thread runtime owns panels, desktop surfaces and required dialogs.
//! EWMH services retain existing WM/session behavior. No GTK plugin ABI or native GTK UI is loaded.

mod appearance;
mod installation;
mod launcher;
mod notifications;
#[path = "../display_scaling/settings.rs"]
mod scaling_settings;
mod shell;

use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::desktop_shell::{DesktopShell, DesktopShellResult};
use hex_toolkit::display_scaling::{OutputScaleConfig, OutputScaleInstallation};
use hex_toolkit::gdk_desktop::{GdkMonitorSnapshot, GdkNativeDisplay};
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem};
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION as STYLE_PRIORITY;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::uri_launcher::{DesktopAppRegistry, DesktopDirectories, UriLaunchEnvironment};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::{Button, Label, OwnedWidget, Window};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

type Result<T> = DesktopShellResult<T>;
const NATIVE_TIMEOUT: Duration = Duration::from_secs(10);
const UPDATE_MS: u64 = 250;
const PANEL_HEIGHT: i32 =
    hex_toolkit::desktop_shell::DesktopComponentPreferences::DEFAULT_PANEL_HEIGHT;
const SPACING: i16 = 6;
const MARGIN: i16 = 10;
const DIALOG_MAX_EDGE: i64 = 480;
const MILLISECONDS_PER_SECOND: u64 = 1000;
const STYLE: &str = r#"
* { border: 0px solid transparent; background-image: none; }
window, viewport { background-color: #f6f5f4; color: #202020; }
.hextk-panel, .hextk-panel viewport { background-color: #ececec; color: #202020; }
.hextk-desktop, .hextk-desktop viewport, .hextk-desktop flowbox { background-color: #253b53; color: #ffffff; }
button, entry, spinbutton { background-color: #ffffff; color: #202020; border: 1px solid #8f8f8f; padding: 4px; }
button:hover { background-color: #dce9f9; }
button:focus, entry:focus { border-color: #3584e4; }
menu { background-color: #ffffff; color: #202020; }
menuitem:hover { background-color: #dce9f9; }
"#;

pub(super) struct App {
    runtime: ApplicationRuntime,
    session_application: hex_toolkit::application::Application,
    display: GdkNativeDisplay,
    backend: DesktopShell,
    menus: MenuEnvironment,
    registry: DesktopAppRegistry,
    directories: DesktopDirectories,
    config: PathBuf,
    desktop_dir: PathBuf,
    scaling_installation: OutputScaleInstallation,
    surfaces: RefCell<BTreeMap<String, shell::OutputSurfaces>>,
    dialogs: RefCell<Vec<Window>>,
    scale_dialogs: RefCell<Vec<scaling_settings::ScalingSettings>>,
    notifications: notifications::NotificationHost,
    busy: Cell<bool>,
    previous_error: RefCell<Option<String>>,
    status_file: Option<PathBuf>,
    preferences: RefCell<Option<hex_toolkit::desktop_shell::DesktopComponentPreferences>>,
    appearance_active: Cell<bool>,
    provider: hex_toolkit::css::CssProvider,
    pending_jobs: Cell<u32>,
    job_sender: std::sync::mpsc::Sender<std::result::Result<(), String>>,
    job_receiver: std::sync::mpsc::Receiver<std::result::Result<(), String>>,
}

pub fn run() -> Result<()> {
    let mut arguments = std::env::args().skip(1);
    let mut config = std::env::var_os("HEXTK_DESKTOP_SCALE_CONFIG").map(PathBuf::from);
    let mut duration = None;
    let mut display = None;
    let mut desktop_dir = None;
    let mut status_file = None;
    let invoked = std::env::args().next().and_then(|path| {
        PathBuf::from(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    });
    let mut role = hex_toolkit::desktop_installation::DESKTOP_COMPONENT_COMMANDS
        .iter()
        .find(|(command, _)| invoked.as_deref() == Some(command))
        .map_or("session", |(_, role)| *role);
    let mut install = false;
    let mut uninstall = false;
    let mut prefix = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--help" => {
                println!(
                    "HexTk native desktop components\n  --session                 Panel, desktop and notification service (default)\n  --window-manager          Native WM for the selected X11 session\n  --start-session           Start the selected Xfce session with native helpers\n  --applications            Find applications or run a command\n  --settings-manager        Native desktop settings dashboard\n  --panel-preferences       Native panel preferences\n  --desktop-preferences     Native desktop preferences\n  --appearance              Font/cursor appearance settings\n  --settings                Display scale settings\n  --logout-dialog           Native session confirmation\n  --config PATH             Shared display scale preferences\n  --desktop-dir PATH        Desktop files directory\n  --display DISPLAY         Explicit X11 display\n  --duration SECONDS        Bound the process lifetime\n  --status-file PATH        Publish native component state for session diagnostics\n  --install                 Install native components under --prefix\n  --uninstall               Remove owned native component installation\n  --prefix PATH             Installation prefix (default: $HOME/.local)"
                );
                return Ok(());
            }
            "--config" => {
                config = Some(PathBuf::from(
                    arguments.next().ok_or("missing configuration path")?,
                ))
            }
            "--duration" => {
                duration = Some(arguments.next().ok_or("missing duration")?.parse::<u64>()?)
            }
            "--display" => display = Some(arguments.next().ok_or("missing display")?),
            "--desktop-dir" => {
                desktop_dir = Some(PathBuf::from(
                    arguments.next().ok_or("missing desktop directory")?,
                ))
            }
            "--status-file" => {
                status_file = Some(PathBuf::from(
                    arguments.next().ok_or("missing status path")?,
                ))
            }
            "--prefix" => prefix = Some(PathBuf::from(arguments.next().ok_or("missing prefix")?)),
            "--install" => install = true,
            "--uninstall" => uninstall = true,
            "--session" => role = "session",
            "--window-manager" => role = "window-manager",
            "--start-session" => role = "start-session",
            "--applications" | "--collapsed" => role = "applications",
            "--minimal" => {}
            "--appearance" => role = "appearance",
            "--settings" => role = "settings",
            "--logout-dialog" => role = "logout",
            "--settings-manager" => role = "settings-manager",
            "--panel-preferences" => role = "panel-preferences",
            "--desktop-preferences" => role = "desktop-preferences",
            _ => return Err(format!("unknown argument {argument}").into()),
        }
    }
    if install && uninstall {
        return Err("choose one installation action".into());
    }
    if !install && !uninstall && prefix.is_none() {
        prefix = std::env::current_exe()?
            .parent()
            .filter(|path| path.file_name().is_some_and(|name| name == "bin"))
            .and_then(|path| path.parent())
            .map(PathBuf::from);
    }
    let prefix = installation::prefix(prefix)?;
    let config = match config {
        Some(config) => config,
        None if !install && !uninstall => {
            hex_toolkit::desktop_installation::DesktopComponentInstallation::from_receipt(&prefix)?
                .map(|selection| selection.preferences_path().to_owned())
                .unwrap_or(OutputScaleConfig::user_path()?)
        }
        None => OutputScaleConfig::user_path()?,
    };
    if install || uninstall {
        return installation::update(&prefix, &config, install);
    }
    if role == "start-session" {
        return installation::start_session(&prefix, &config, display.as_deref());
    }
    let config = hex_toolkit::display_scaling::policy_path(&config)?;
    if role == "window-manager" {
        let display = display
            .or_else(|| std::env::var("DISPLAY").ok())
            .ok_or("no X11 display")?;
        let mut manager = hex_toolkit::desktop_wm::DesktopWindowManager::connect(&display)?;
        manager.set_appearance_path(
            hex_toolkit::desktop_scale_bridge::DesktopScaleBridgeProfile::path_for(&config),
        );
        return manager.run(duration.map(Duration::from_secs));
    }
    let runtime = ApplicationRuntime::default();
    let initialization = GtkInitialization::new(&runtime);
    let mut arguments = vec!["hextk-desktop-session".to_owned()];
    if let Some(display) = display {
        arguments.extend(["--display".to_owned(), display]);
    }
    if !runtime
        .context()
        .wait_future(initialization.init_check(&mut arguments), NATIVE_TIMEOUT)?
    {
        return Err("could not initialize the native X11 display".into());
    }
    let display = runtime
        .display_manager()
        .get_default_display()
        .ok_or("no native display")?;
    runtime.context().wait_future(
        display.desktop_scale_policy(
            hex_toolkit::x11::scale_policy::ScalePolicyCommand::Inspect {
                path: config.clone(),
            },
        ),
        NATIVE_TIMEOUT,
    )??;
    let styles = initialization.style_environment();
    let provider = hex_toolkit::css::CssProvider::new();
    provider.load_from_data(STYLE, STYLE_PRIORITY)?;
    styles.add_css_provider_for_screen(
        &display.get_default_screen().identity(),
        &provider,
        STYLE_PRIORITY,
    );
    let directories = DesktopDirectories::from_environment();
    let menus =
        MenuEnvironment::with_image_provider(Rc::new(runtime.window_environment().icon_theme()));
    menus.set_window_environment(&runtime.window_environment());
    let scaling_installation = OutputScaleInstallation::for_user(
        Some(&prefix),
        None,
        hex_toolkit::display_scaling::OutputScaleStartup::user_entry_path()?,
        config.clone(),
        None,
    )?;
    let notifications = notifications::NotificationHost::new(role == "session")?;
    let session_application =
        hex_toolkit::application::Application::new(Some("org.hextk.Desktop"), &runtime)?;
    session_application.set_flags(hex_toolkit::application::ApplicationFlags::NON_UNIQUE)?;
    session_application
        .set_session_policy(hex_toolkit::application::ApplicationSessionPolicy::Desktop)?;
    session_application
        .set_register_session(role == "session" && std::env::var_os("SESSION_MANAGER").is_some());
    // Native drawing waits use the runtime loop. Lifecycle sources belong to this separate
    // application loop, so a close cannot accidentally quit only an inner drawing wait.
    session_application.register()?;
    let quit = session_application.main_loop();
    display.connect_closed(move |_| {
        quit.main_quit();
    });
    let (job_sender, job_receiver) = std::sync::mpsc::channel();
    let app = Rc::new(App {
        backend: DesktopShell::new(&display),
        display,
        menus,
        registry: DesktopAppRegistry::new(&directories),
        directories,
        desktop_dir: desktop_dir.unwrap_or_else(installation::desktop_directory),
        runtime: runtime.clone(),
        session_application,
        config,
        scaling_installation,
        surfaces: RefCell::new(BTreeMap::new()),
        dialogs: RefCell::new(Vec::new()),
        scale_dialogs: RefCell::new(Vec::new()),
        notifications,
        busy: Cell::new(false),
        previous_error: RefCell::new(None),
        status_file,
        preferences: RefCell::new(None),
        appearance_active: Cell::new(false),
        provider,
        pending_jobs: Cell::new(0),
        job_sender,
        job_receiver,
    });
    app.report(app.update_preferences());
    app.report(app.apply_appearance());
    match role {
        "appearance" => app.appearance()?,
        "settings" => app.scaling()?,
        "logout" => app.logout_dialog()?,
        "settings-manager" => app.settings_manager()?,
        "panel-preferences" => app.preferences_dialog(true)?,
        "desktop-preferences" => app.preferences_dialog(false)?,
        "applications" => app.applications()?,
        _ => app.refresh()?,
    }
    let weak = Rc::downgrade(&app);
    app.session_application
        .main_loop()
        .timeout_add(UPDATE_MS, move || {
            let Some(app) = weak.upgrade() else {
                return false;
            };
            app.finish_jobs();
            if app.session_application.quit_requested() {
                app.session_application.main_loop().main_quit();
                return false;
            }
            if role == "session" {
                app.report(app.refresh());
            } else if app.pending_jobs.get() == 0
                && app
                    .dialogs
                    .borrow()
                    .iter()
                    .all(|window| closed_window(window))
                && app
                    .scale_dialogs
                    .borrow()
                    .iter()
                    .all(|dialog| closed_window(&dialog.window))
            {
                app.session_application.main_loop().main_quit();
                return false;
            }
            true
        })?;
    if let Some(seconds) = duration {
        let quit = app.session_application.main_loop();
        app.session_application.main_loop().timeout_add(
            seconds
                .checked_mul(MILLISECONDS_PER_SECOND)
                .ok_or("duration overflow")?,
            move || {
                quit.main_quit();
                false
            },
        )?;
    }
    app.session_application.main_loop().main()?;
    for surface in app.surfaces.borrow().values() {
        surface.destroy();
    }
    for dialog in app.dialogs.borrow().iter() {
        dialog.widget().destroy();
    }
    Ok(())
}

impl App {
    fn report(&self, result: Result<()>) {
        match result {
            Ok(()) => {
                self.previous_error.borrow_mut().take();
            }
            Err(error) => {
                let message = error.to_string();
                if self.previous_error.borrow().as_ref() != Some(&message) {
                    eprintln!("native desktop: {message}");
                }
                self.previous_error.replace(Some(message));
            }
        }
    }

    fn launch(self: &Rc<Self>, id: &str) {
        let result = self.registry.launch_application(
            id,
            &UriLaunchEnvironment {
                display: Some(self.display.get_name().into()),
                parent: None,
            },
        );
        if let Err(error) = result {
            self.error_dialog(&error.to_string());
        }
    }

    fn error_dialog(self: &Rc<Self>, message: &str) {
        let result = (|| -> Result<()> {
            let root = column();
            let label = Label::new(message);
            label.set_line_wrap(true)?;
            add(&root, OwnedWidget::new(label), false)?;
            let window = self.dialog("Desktop action", &root)?;
            let close = Button::new("Close");
            let weak = window.downgrade();
            close.connect_clicked(move |_| {
                if let Some(window) = weak.upgrade() {
                    window.widget().destroy();
                }
            })?;
            add(&root, OwnedWidget::new(close), false)?;
            Ok(())
        })();
        self.report(result);
    }

    fn dialog(&self, title: &str, root: &WidgetBox) -> Result<Window> {
        let window = Window::with_environment(&self.runtime.window_environment())?;
        window.set_title(Some(title))?;
        let monitor = self
            .display
            .get_primary_monitor()
            .ok_or("no display output")?
            .snapshot();
        let width = monitor
            .scale
            .unscale_edge(i64::from(monitor.native_bounds.width()))?
            .saturating_sub(i64::from(MARGIN) * 2)
            .clamp(1, DIALOG_MAX_EDGE) as i32;
        let height = monitor
            .scale
            .unscale_edge(i64::from(monitor.native_bounds.height()))?
            .saturating_sub(i64::from(self.panel_height()) + i64::from(MARGIN) * 2)
            .clamp(1, DIALOG_MAX_EDGE) as i32;
        window.set_default_size(width, height)?;
        let viewport = hex_toolkit::ScrolledWindow::new()?;
        viewport.set_child(Some(OwnedWidget::new(root.clone())))?;
        window.set_child(Some(&OwnedWidget::new(viewport)))?;
        window.widget().show_all()?;
        if let Some(error) = window.take_native_error() {
            return Err(error.into());
        }
        self.dialogs
            .borrow_mut()
            .retain(|window| !window.widget().is_destroyed());
        self.dialogs.borrow_mut().push(window.clone());
        Ok(window)
    }

    fn scaling(&self) -> Result<()> {
        let dialog = scaling_settings::ScalingSettings::new(
            &self.runtime,
            &self.display,
            self.config.clone(),
            self.scaling_installation.startup(),
            &self.runtime.window_environment().style_environment(),
        )?;
        dialog.window.widget().show()?;
        self.scale_dialogs
            .borrow_mut()
            .retain(|dialog| !dialog.window.widget().is_destroyed());
        self.scale_dialogs.borrow_mut().push(dialog);
        Ok(())
    }

    fn menu(self: &Rc<Self>) -> Result<Menu> {
        let menu = Menu::new(&self.menus)?;
        for (label, action) in [
            ("Display scaling", "scaling"),
            ("Appearance", "appearance"),
            ("Find an application", "applications"),
            ("Desktop settings", "settings-manager"),
            ("Log out…", "logout"),
        ] {
            let item = MenuItem::new_with_label(label)?;
            let weak = Rc::downgrade(self);
            item.connect_activate(move |_| {
                if let Some(app) = weak.upgrade() {
                    let result = match action {
                        "scaling" => app.scaling(),
                        "appearance" => app.appearance(),
                        "applications" => app.applications(),
                        "settings-manager" => app.settings_manager(),
                        _ => app.logout_dialog(),
                    };
                    app.report(result);
                }
            });
            menu.shell().append(&item)?;
        }
        let mut applications = self.registry.applications();
        applications.retain(|app| app.should_show);
        applications.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        for application in applications {
            let item = MenuItem::new_with_label(&application.name)?;
            let weak = Rc::downgrade(self);
            item.connect_activate(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.launch(&application.id);
                }
            });
            menu.shell().append(&item)?;
        }
        menu.widget().show_all()?;
        Ok(menu)
    }
}

fn column() -> WidgetBox {
    let root = WidgetBox::new(BoxOrientation::Vertical, SPACING);
    let _ = root
        .widget()
        .set_margins(hex_toolkit::widget_layout::WidgetMargins {
            left: MARGIN,
            right: MARGIN,
            top: MARGIN,
            bottom: MARGIN,
        });
    root
}

fn add(parent: &WidgetBox, child: OwnedWidget, expand: bool) -> Result<()> {
    child.widget_state().show()?;
    parent.pack_start(child, expand, true, 0)?;
    Ok(())
}

// An external WM destroy can retire the native resource before the widget's delete dispatch.
fn closed_window(window: &Window) -> bool {
    window.widget().is_destroyed()
        || window
            .widget()
            .get_window()
            .is_some_and(|native| native.is_destroyed())
}
