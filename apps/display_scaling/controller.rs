//! Module: hex_toolkit.apps.display_scaling
//! Purpose: Provide a native session controller for persistent per-connector UI scales.
//! Created: 2026-11-24
//! Architecture: Explicit commands atomically save preferences and publish HexTk RandR metadata.
//! Watch mode reloads and reconciles once per second, including newly connected outputs.

#[path = "settings.rs"]
mod settings;

use hex_toolkit::desktop_scale_bridge::{
    DesktopScaleBridgeBlocker, DesktopScaleBridgePlan, DesktopScaleBridgeProfile, XfceScaleBridge,
};
use hex_toolkit::display_scaling::{
    OutputScaleConfig, OutputScaleInstallation, OutputScaleStartup,
};
use hex_toolkit::{GdkNativeDisplayManager, MainContext, ScaleFactor};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const NATIVE_TIMEOUT: Duration = Duration::from_secs(10);
const RECONCILE_INTERVAL: Duration = Duration::from_secs(1);
const PERCENT_DENOMINATOR: u32 = 100;
const HELP: &str = "HexTk display scale controller
  --install                 Install a stable executable and enable login restoration
  --uninstall               Remove installed files; retain preferences and disable login restoration
  --prefix PATH             Install prefix (default: $HOME/.local)
  --applications-dir PATH   Override the desktop launcher directory (default: XDG data directory)
  --settings                Open display scaling settings (default with no actions)
  --enable-autostart        Enable restoration at login
  --disable-autostart       Disable restoration at login
  --autostart-file PATH     Select a login entry instead of the user default
  --list                    List active output names and effective scales
  --set OUTPUT PERCENT      Save and apply a scale, for example --set eDP-1 125
  --reset OUTPUT            Save removal of the HexTk override (desktop default)
  --watch                   Reconcile saved preferences and output reconnects each second
  --bridge-xfce             Enable shared appearance and compatible GTK/Xfce integer scaling
  --bridge-off              Stop bridge publication; retain current Xfconf choices
  --bridge-status           Report bridge capability for the current active outputs
  --config PATH             Configuration file (default: XDG_CONFIG_HOME/hextk/display-scales.json)
  --display DISPLAY         X11 display (default: DISPLAY)
  --duration SECONDS        Bound watch mode, for testing
  --help                    Show this help
Preferences match connector names. The opt-in Xfce bridge requires xfsettingsd. Shared font/cursor
settings work on fractional/mixed layouts; GTK window scaling requires explicit identical integer
scales on every output. GTK fractional/mixed window scaling still needs component adaptation.
Run --watch at session start; --bridge-status is read-only.";

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let mut path = None;
    let mut display_name = None;
    let mut change = None;
    let mut watch = false;
    let mut list = false;
    let mut duration = None;
    let mut settings = false;
    let mut startup_change = None;
    let mut startup_path = None;
    let mut installation_change = None;
    let mut prefix = None;
    let mut applications = None;
    let mut bridge_change = None;
    let mut bridge_status = false;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "--config" => {
                path = Some(PathBuf::from(
                    arguments.next().ok_or("--config needs a path")?,
                ))
            }
            "--display" => display_name = Some(arguments.next().ok_or("--display needs a name")?),
            "--duration" => {
                duration = Some(Duration::from_secs(
                    arguments
                        .next()
                        .ok_or("--duration needs seconds")?
                        .parse()?,
                ))
            }
            "--settings" => settings = true,
            "--install" | "--uninstall" => {
                if installation_change.is_some() {
                    return Err("choose one installation action".into());
                }
                installation_change = Some(argument == "--install");
            }
            "--prefix" | "--applications-dir" => {
                let value = absolute(PathBuf::from(
                    arguments
                        .next()
                        .ok_or("installation directory is missing")?,
                ))?;
                if argument == "--prefix" {
                    prefix = Some(value);
                } else {
                    applications = Some(value);
                }
            }
            "--enable-autostart" | "--disable-autostart" => {
                if startup_change.is_some() {
                    return Err("choose one login startup action".into());
                }
                startup_change = Some(argument == "--enable-autostart");
            }
            "--autostart-file" => {
                startup_path = Some(PathBuf::from(
                    arguments.next().ok_or("--autostart-file needs a path")?,
                ))
            }
            "--list" => list = true,
            "--bridge-status" => bridge_status = true,
            "--bridge-xfce" | "--bridge-off" => {
                if bridge_change.is_some() {
                    return Err("choose one bridge action".into());
                }
                bridge_change = Some(argument == "--bridge-xfce");
            }
            "--watch" => watch = true,
            "--set" | "--reset" => {
                if change.is_some() {
                    return Err("one preference change per invocation is supported".into());
                }
                let name = arguments.next().ok_or("output name is missing")?;
                let preference = if argument == "--set" {
                    let percent = arguments.next().ok_or("--set needs a percentage")?;
                    let percent = percent.strip_suffix('%').unwrap_or(&percent).parse()?;
                    Some(ScaleFactor::new(percent, PERCENT_DENOMINATOR)?)
                } else {
                    None
                };
                change = Some((name, preference));
            }
            _ => return Err(format!("unknown argument {argument}; use --help").into()),
        }
    }
    if !list
        && !watch
        && change.is_none()
        && startup_change.is_none()
        && installation_change.is_none()
        && bridge_change.is_none()
        && !bridge_status
    {
        settings = true;
    }
    if installation_change.is_some()
        && (settings
            || list
            || watch
            || change.is_some()
            || duration.is_some()
            || bridge_change.is_some()
            || bridge_status)
    {
        return Err("installation is a separate action".into());
    }
    if installation_change == Some(false) && startup_change.is_some() {
        return Err("uninstall already disables login restoration".into());
    }
    if (prefix.is_some() || applications.is_some() || startup_path.is_some())
        && !settings
        && startup_change.is_none()
        && installation_change.is_none()
    {
        return Err(
            "installation paths require settings, startup or an installation action".into(),
        );
    }
    if duration.is_some() && !watch && !settings {
        return Err("--duration requires --watch or --settings".into());
    }
    if settings && (list || watch || change.is_some() || bridge_change.is_some() || bridge_status) {
        return Err("--settings is a separate action".into());
    }
    let preferences_path = if settings
        || startup_change.is_some()
        || installation_change.is_some()
        || watch
        || change.is_some()
        || bridge_change.is_some()
        || bridge_status
    {
        Some(match path {
            Some(path) => absolute(path)?,
            None => OutputScaleConfig::user_path()?,
        })
    } else {
        None
    };
    if settings || startup_change.is_some() || installation_change.is_some() {
        let preferences_path = preferences_path
            .as_ref()
            .ok_or("missing configuration path")?;
        let startup_path = match startup_path {
            Some(path) => absolute(path)?,
            None => OutputScaleStartup::user_entry_path()?,
        };
        let installation = OutputScaleInstallation::for_user(
            prefix.as_deref(),
            applications.as_deref(),
            startup_path,
            preferences_path.clone(),
            display_name.clone(),
        )?;
        if let Some(install) = installation_change {
            if install {
                installation.install(&std::env::current_exe()?, startup_change)?;
                println!("Installed {}", installation.executable_path().display());
                println!(
                    "Settings launcher: {}",
                    installation.application_entry_path().display()
                );
                println!(
                    "Login entry: {}",
                    installation.startup().entry_path().display()
                );
            } else {
                installation.uninstall()?;
                println!(
                    "Removed {}; preferences retained",
                    installation.executable_path().display()
                );
            }
            return Ok(());
        }
        let startup = installation.startup();
        // A development/example invocation may bootstrap the stable executable. Merely opening
        // settings preserves disabled login restoration; explicit enable selects it intentionally.
        if startup_change == Some(true) || (settings && !installation.is_installed()?) {
            let enabled = startup_change.unwrap_or(startup.is_enabled()?);
            installation.install(&std::env::current_exe()?, Some(enabled))?;
        }
        if let Some(enabled) = startup_change {
            startup.set_enabled(enabled)?;
            println!(
                "Login restoration {}: {}",
                if enabled { "enabled" } else { "disabled" },
                startup.entry_path().display()
            );
            if !settings
                && !list
                && !watch
                && change.is_none()
                && bridge_change.is_none()
                && !bridge_status
            {
                return Ok(());
            }
        }
        if settings {
            return run_settings(preferences_path.clone(), startup, display_name, duration);
        }
    }
    if let Some(enabled) = bridge_change {
        let profile_path = DesktopScaleBridgeProfile::path_for(
            preferences_path
                .as_ref()
                .ok_or("missing configuration path")?,
        );
        let mut profile = DesktopScaleBridgeProfile::load(&profile_path)?;
        profile.enabled = enabled;
        profile.save(&profile_path)?;
        println!("Saved {}", profile_path.display());
        if !enabled && !list && !watch && change.is_none() && !bridge_status {
            println!("Xfce bridge disabled; current Xfconf choices retained");
            return Ok(());
        }
    }
    let context = MainContext::new();
    let manager = GdkNativeDisplayManager::new();
    let name = display_name
        .or_else(|| std::env::var("DISPLAY").ok())
        .ok_or("DISPLAY is unset")?;
    let display = context.wait_future(
        manager.open_display(
            &name,
            hex_toolkit::toolkit_init::xauthority_cookie(&name),
            NATIVE_TIMEOUT,
        ),
        NATIVE_TIMEOUT,
    )??;
    let path = preferences_path;
    let publish_bridge = change.is_some() || bridge_change == Some(true);
    if let Some((name, scale)) = change {
        let path = path.as_ref().ok_or("missing configuration path")?;
        let mut config = OutputScaleConfig::load(path)?;
        config.set(&name, scale)?;
        config.save(path)?;
        println!("Saved {}", path.display());
        let report =
            context.wait_future(display.apply_output_scale_config(&config), NATIVE_TIMEOUT)??;
        for name in report.unavailable {
            println!("{name}: saved for reconnect");
        }
    }
    if publish_bridge || bridge_status {
        let path = path.as_ref().ok_or("missing configuration path")?;
        let config = OutputScaleConfig::load(path)?;
        if bridge_change == Some(true) {
            context.wait_future(display.apply_output_scale_config(&config), NATIVE_TIMEOUT)??;
        }
        println!(
            "{}",
            reconcile_bridge(&context, &display, path, &config, publish_bridge)?
        );
    }
    if list {
        for index in 0..display.get_n_monitors() {
            let monitor = display.get_monitor(index).ok_or("monitor disappeared")?;
            let snapshot = monitor.snapshot();
            let scale = snapshot.scale;
            let percent = f64::from(scale.numerator()) * f64::from(PERCENT_DENOMINATOR)
                / f64::from(scale.denominator());
            println!(
                "{}\t{}/{}\t{percent}%",
                snapshot.plug_name,
                scale.numerator(),
                scale.denominator()
            );
        }
    }
    if watch {
        let start = Instant::now();
        let mut previous_error = None;
        let mut previous_bridge = None;
        loop {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                context.wait_future(display.sync(), NATIVE_TIMEOUT)??;
                let config =
                    OutputScaleConfig::load(path.as_ref().ok_or("missing configuration path")?)?;
                context
                    .wait_future(display.apply_output_scale_config(&config), NATIVE_TIMEOUT)??;
                let status = reconcile_bridge(
                    &context,
                    &display,
                    path.as_ref().ok_or("missing configuration path")?,
                    &config,
                    true,
                )?;
                if previous_bridge.as_ref() != Some(&status) {
                    println!("{status}");
                    previous_bridge = Some(status);
                }
                Ok(())
            })();
            match result {
                Ok(()) => previous_error = None,
                Err(error) => {
                    if display.worker().is_closed() {
                        return Err(error);
                    }
                    let message = error.to_string();
                    if previous_error.as_ref() != Some(&message) {
                        eprintln!("scale reconciliation: {message}");
                    }
                    previous_error = Some(message);
                }
            }
            if duration.is_some_and(|duration| start.elapsed() >= duration) {
                break;
            }
            std::thread::sleep(RECONCILE_INTERVAL);
        }
    }
    Ok(())
}

fn reconcile_bridge(
    context: &MainContext,
    display: &hex_toolkit::GdkNativeDisplay,
    path: &std::path::Path,
    config: &OutputScaleConfig,
    publish: bool,
) -> Result<String, Box<dyn std::error::Error>> {
    let profile = DesktopScaleBridgeProfile::load(&DesktopScaleBridgeProfile::path_for(path))?;
    if !profile.enabled {
        return Ok("Xfce bridge: disabled".into());
    }
    // GDK exposes only the selected screen; the native setup is needed to reject an
    // accidental global Xfconf publication across independently managed X screens.
    use hex_toolkit::x11::{X11DesktopOperation, X11DesktopResult};
    use hex_toolkit::x11_worker::{X11Operation, X11OperationResult};
    let operation = display
        .worker()
        .submit(X11Operation::Desktop(X11DesktopOperation::Setup))
        .map_err(|error| error.error)?;
    let X11OperationResult::Desktop(X11DesktopResult::Setup { setup, .. }) =
        context.wait_future(operation, NATIVE_TIMEOUT)??
    else {
        return Err("unexpected native setup reply".into());
    };
    let names: Vec<_> = (0..display.get_n_monitors())
        .filter_map(|index| {
            display
                .get_monitor(index)
                .map(|monitor| monitor.snapshot().plug_name)
        })
        .collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    match profile.plan(config, &names, setup.screens.len())? {
        DesktopScaleBridgePlan::Disabled => Ok("Xfce bridge: disabled".into()),
        DesktopScaleBridgePlan::Blocked(reason) => {
            let appearance = matches!(
                reason,
                DesktopScaleBridgeBlocker::FractionalScale | DesktopScaleBridgeBlocker::MixedScales
            );
            if appearance && publish {
                let report = XfceScaleBridge::connect_session()?.publish_appearance(&profile)?;
                Ok(format!(
                    "Xfce window scaling blocked: {reason}; shared appearance reconciled at existing GTK scale {} (xfsettingsd required)",
                    report.gtk_window_scale
                ))
            } else {
                Ok(format!(
                    "Xfce bridge blocked: {reason}; {}",
                    if appearance {
                        "shared appearance available; status only, no settings published"
                    } else {
                        "no settings published"
                    }
                ))
            }
        }
        DesktopScaleBridgePlan::Publish(settings) => {
            if publish {
                XfceScaleBridge::connect_session()?.publish(&settings)?;
            }
            Ok(format!(
                "Xfce bridge: compatible uniform integer layout; {} (xfsettingsd required)",
                if publish {
                    "Xfconf reconciled"
                } else {
                    "status only; no settings published"
                }
            ))
        }
    }
}

fn absolute(path: PathBuf) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn run_settings(
    path: PathBuf,
    startup: OutputScaleStartup,
    display_name: Option<String>,
    duration: Option<Duration>,
) -> Result<(), Box<dyn std::error::Error>> {
    use hex_toolkit::application::ApplicationRuntime;
    use hex_toolkit::toolkit_init::GtkInitialization;
    let runtime = ApplicationRuntime::default();
    let initialization = GtkInitialization::new(&runtime);
    let mut arguments = vec!["display_scaling".to_owned()];
    if let Some(name) = display_name {
        arguments.extend(["--display".to_owned(), name]);
    }
    if !runtime
        .context()
        .wait_future(initialization.init_check(&mut arguments), NATIVE_TIMEOUT)?
    {
        return Err("could not initialize the native display".into());
    }
    let display = runtime
        .display_manager()
        .get_default_display()
        .ok_or("no native display")?;
    let dialog = settings::ScalingSettings::new(
        &runtime,
        &display,
        path,
        startup,
        &initialization.style_environment(),
    )?;
    let main_loop = runtime.main_loop();
    let quit = main_loop.clone();
    dialog.window.widget().connect_changed(move |change| {
        if matches!(change, hex_toolkit::widget::WidgetChange::Destroyed) {
            quit.main_quit();
        }
    })?;
    dialog.window.widget().show()?;
    if let Some(error) = dialog.window.take_native_error() {
        return Err(Box::new(error));
    }
    if let Some(duration) = duration {
        let milliseconds = u64::try_from(duration.as_millis())?;
        let quit = main_loop.clone();
        main_loop.timeout_add(milliseconds, move || {
            quit.main_quit();
            false
        })?;
    }
    main_loop.main()?;
    if let Some(error) = dialog.window.widget().take_native_draw_error() {
        return Err(Box::new(error));
    }
    dialog.window.widget().destroy();
    Ok(())
}
