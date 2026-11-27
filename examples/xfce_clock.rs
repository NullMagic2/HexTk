//! Module: hex_toolkit.examples.xfce_clock
//! Purpose: Host the migrated Xfce digital clock face in a real, live-scaled HexTk window.
//! Created: 2026-11-24
//! Architecture: Initializes native services and drives a one-second wall-clock update. The
//! --seconds option enables seconds; --duration N bounds a smoke run. Device scale follows the
//! monitor through HexTk. Digital-face migration is GPL-2.0-or-later; see component provenance.

#[path = "xfce_clock/component.rs"]
mod component;

use component::{DigitalClock, DigitalLayout};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::local_time::{LocalTimeZone, LocaleTime, unix_now};
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::{GdkNativeDisplayManager, OwnedWidget, Window};
use std::time::Duration;

const INITIAL_WIDTH: i32 = 220;
const INITIAL_HEIGHT: i32 = 72;
const UPDATE_MILLISECONDS: u64 = 1_000;
const INITIALIZATION_TIMEOUT: Duration = Duration::from_secs(30);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().collect::<Vec<_>>();
    let seconds = arguments.iter().any(|argument| argument == "--seconds");
    arguments.retain(|argument| argument != "--seconds");
    let duration = if let Some(index) = arguments
        .iter()
        .position(|argument| argument == "--duration")
    {
        let value: u64 = arguments
            .get(index + 1)
            .ok_or("--duration needs seconds")?
            .parse()?;
        arguments.drain(index..=index + 1);
        Some(
            value
                .checked_mul(UPDATE_MILLISECONDS)
                .ok_or("duration overflow")?,
        )
    } else {
        None
    };
    let layout = if arguments.iter().any(|argument| argument == "--time-only") {
        DigitalLayout::Time
    } else if arguments.iter().any(|argument| argument == "--date-only") {
        DigitalLayout::Date
    } else if arguments.iter().any(|argument| argument == "--time-first") {
        DigitalLayout::TimeDate
    } else {
        DigitalLayout::DateTime
    };
    arguments.retain(|argument| {
        !matches!(
            argument.as_str(),
            "--time-only" | "--date-only" | "--time-first"
        )
    });
    let manager = GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let initialization = GtkInitialization::new(&runtime);
    let context = runtime.context();
    if !context.wait_future(
        initialization.init_check(&mut arguments),
        INITIALIZATION_TIMEOUT,
    )? {
        return Err("could not initialize the native display".into());
    }
    let clock = DigitalClock::new(layout, seconds)?;
    let zone = LocalTimeZone::local();
    let locale = LocaleTime::from_environment();
    clock.refresh_at(unix_now(), &zone, &locale)?;
    let window = Window::with_environment(&runtime.window_environment())?;
    window.set_title(Some("HexTk — Xfce digital clock"))?;
    window.set_default_size(INITIAL_WIDTH, INITIAL_HEIGHT)?;
    window.set_child(Some(&OwnedWidget::new(clock.root.clone())))?;
    window.widget().show()?;
    if let Some(error) = window.take_native_error() {
        return Err(Box::new(error));
    }
    let main_loop = runtime.main_loop();
    let quit = main_loop.clone();
    window.widget().connect_changed(move |change| {
        if matches!(change, hex_toolkit::widget::WidgetChange::Destroyed) {
            quit.main_quit();
        }
    })?;
    main_loop.timeout_add(UPDATE_MILLISECONDS, move || {
        if let Err(error) = clock.refresh_at(unix_now(), &zone, &locale) {
            eprintln!("clock update: {error}");
            return false;
        }
        true
    })?;
    if let Some(duration) = duration {
        let quit = main_loop.clone();
        main_loop.timeout_add(duration, move || {
            quit.main_quit();
            false
        })?;
    }
    main_loop.main()?;
    window.widget().destroy();
    Ok(())
}
