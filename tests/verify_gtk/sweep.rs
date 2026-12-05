//! Module: hex_toolkit.tests.verify_gtk.sweep
//! Purpose: Share the sweep tables, lifecycle phases, Xvfb scene and notify recorder of the Gtk
//! sweep batches.
//! Created: 2026-11-22
//! Architecture: A sweep drives many members through the same phases and compares each result
//! with GTK 3.24's. ProbeTable reads a C probe's output (key fields then values, '|' separated)
//! so the expected rows stay exactly as GTK printed them; Sweep collects every mismatching row
//! and fails once with the full list. Scene opens the xvfb-run display through gtk_init and
//! places a widget in a Phase inside a native toplevel; dropping it closes its displays and runs
//! queued work so no X connection outlives the test. Notes records notify names in order.

use crate::fixture::{NameLog, bind_text_services, open_runtime_display};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::fmt::Debug;
use std::time::{Duration, Instant};

/// Upper bound of one settle loop.
pub const SETTLE_DEADLINE: Duration = Duration::from_secs(5);
const PUMP_STEP: Duration = Duration::from_millis(2);
/// Upper bound of the work a scene's closing displays leave on its context.
const CLOSE_DEADLINE: Duration = Duration::from_secs(2);
const PROGRAM_NAME: &str = "verify_gtk";
/// The default size of every scene toplevel, as the probes' gtk_window_set_default_size.
pub const SCENE_WIDTH: i32 = 100;
pub const SCENE_HEIGHT: i32 = 80;

/// The lifecycle states a sweep visits, named as the probes print them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    /// Created and never parented or realized.
    Unrealized,
    /// Shown inside a mapped native toplevel.
    Mapped,
    /// Mapped once, then hidden: realized but unmapped.
    Hidden,
    /// Mapped once, then destroyed while the test still holds it.
    Destroyed,
    /// Mapped once, then its toplevel (the owner) is destroyed while the test holds the widget.
    OwnerDropped,
}

impl Phase {
    pub const ALL: [Phase; 4] = [
        Phase::Unrealized,
        Phase::Mapped,
        Phase::Hidden,
        Phase::Destroyed,
    ];

    /// The four phases plus the owner-dropped one.
    pub const WITH_OWNER_DROP: [Phase; 5] = [
        Phase::Unrealized,
        Phase::Mapped,
        Phase::Hidden,
        Phase::Destroyed,
        Phase::OwnerDropped,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Phase::Unrealized => "unrealized",
            Phase::Mapped => "mapped",
            Phase::Hidden => "hidden",
            Phase::Destroyed => "destroyed",
            Phase::OwnerDropped => "owner-dropped",
        }
    }
}

/// Collects mismatching rows of one sweep; finish fails with all of them at once.
pub struct Sweep {
    title: String,
    rows: usize,
    misses: Vec<String>,
}

impl Sweep {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_owned(),
            rows: 0,
            misses: Vec::new(),
        }
    }

    /// One table row: the member and state name the row in the failure list.
    pub fn check<T: PartialEq + Debug>(&mut self, member: &str, state: &str, got: T, want: T) {
        self.rows += 1;
        if got != want {
            self.misses
                .push(format!("{member} [{state}]: got {got:?}, want {want:?}"));
        }
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Compares a scenario's rows with the probe's rows of the same scenario, position by
    /// position; a missing or extra row is a mismatch too.
    pub fn check_scenario(&mut self, scenario: &str, got: &[String], want: &[&str]) {
        let length = got.len().max(want.len());
        for index in 0..length {
            let got = got.get(index).map_or("<missing>", String::as_str);
            let want = want.get(index).copied().unwrap_or("<missing>");
            self.check(scenario, &format!("row {index}"), got, want);
        }
    }

    /// Fails with every mismatching row; a sweep that checked nothing fails too.
    pub fn finish(self) {
        assert!(self.rows > 0, "{}: the sweep checked no rows", self.title);
        assert!(
            self.misses.is_empty(),
            "{}: {} of {} rows differ from GTK:\n{}",
            self.title,
            self.misses.len(),
            self.rows,
            self.misses.join("\n")
        );
    }
}

/// A probe's output: each line is key fields then value fields, '|' separated; '#' lines are
/// the generator header. Keys keep the probe's order.
pub struct ProbeTable {
    rows: Vec<(String, String)>,
}

impl ProbeTable {
    pub fn parse(text: &str, key_fields: usize) -> Self {
        let rows = text
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let fields: Vec<&str> = line.split('|').collect();
                assert!(fields.len() > key_fields, "probe row too short: {line}");
                (
                    fields[..key_fields].join("|"),
                    fields[key_fields..].join("|"),
                )
            })
            .collect();
        Self { rows }
    }

    pub fn rows(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rows
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// The value fields of every row with this key, in probe order (scenario logs).
    pub fn values(&self, key: &str) -> Vec<&str> {
        self.rows
            .iter()
            .filter(|(candidate, _)| candidate == key)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    /// The value fields of the row with this key; panics when the probe has no such row.
    pub fn want(&self, key: &str) -> &str {
        self.rows
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value.as_str())
            .unwrap_or_else(|| panic!("probe has no row {key}"))
    }
}

/// Keeps a placed widget's toplevel alive for the test and destroys it afterwards.
pub struct Placed {
    window: Option<Window>,
}

impl Placed {
    pub fn window(&self) -> Option<&Window> {
        self.window.as_ref()
    }
}

impl Drop for Placed {
    fn drop(&mut self) {
        if let Some(window) = self.window.take() {
            window.widget().destroy();
        }
    }
}

/// The xvfb-run display opened through gtk_init; toplevels made here realize natively.
pub struct Scene {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
}

impl Scene {
    pub fn open() -> Self {
        let (runtime, init) = open_runtime_display(PROGRAM_NAME);
        Self {
            runtime,
            _init: init,
        }
    }

    pub fn runtime(&self) -> &ApplicationRuntime {
        &self.runtime
    }

    /// A hidden toplevel of the scene size with the fixture text services.
    pub fn window(&self) -> Window {
        let window = Window::with_environment(&self.runtime.window_environment()).unwrap();
        window.set_default_size(SCENE_WIDTH, SCENE_HEIGHT).unwrap();
        bind_text_services(&window.widget());
        window
    }

    /// Iterates the runtime context until the condition holds; false after the deadline.
    pub fn settle_until(&self, mut condition: impl FnMut() -> bool) -> bool {
        let context = self.runtime.context();
        let start = Instant::now();
        while start.elapsed() < SETTLE_DEADLINE {
            if condition() {
                return true;
            }
            let _ = context.iteration();
            std::thread::sleep(PUMP_STEP);
        }
        condition()
    }

    /// Iterates the runtime context for the whole period.
    pub fn settle_for(&self, period: Duration) {
        let start = Instant::now();
        assert!(self.settle_until(|| start.elapsed() >= period));
    }

    /// Drives an unparented widget into the phase: Unrealized leaves it alone; the others show
    /// it in a mapped toplevel, then hide or destroy it or the toplevel (the probes' place()).
    pub fn place(&self, child: &OwnedWidget, phase: Phase) -> Placed {
        if phase == Phase::Unrealized {
            return Placed { window: None };
        }
        let widget = child.widget_state();
        let window = self.window();
        window.set_child(Some(child)).unwrap();
        widget.show().unwrap();
        window.widget().show().unwrap();
        assert!(
            self.settle_until(|| widget.get_mapped()),
            "the placed widget maps"
        );
        match phase {
            Phase::Hidden => widget.hide().unwrap(),
            Phase::Destroyed => widget.destroy(),
            Phase::OwnerDropped => {
                window.widget().destroy();
                return Placed { window: None };
            }
            _ => {}
        }
        Placed {
            window: Some(window),
        }
    }
}

impl Drop for Scene {
    /// Destroys live toplevels, closes the displays, then runs queued tasks (clipboard releases
    /// on their own connection; an unrun task holds its context and keeps that connection open).
    fn drop(&mut self) {
        let unwinding = std::thread::panicking();
        if !unwinding {
            for window in self.runtime.window_environment().list_toplevels() {
                window.widget().destroy();
            }
        }
        for display in self.runtime.display_manager().list_displays() {
            display.close();
        }
        if unwinding {
            return;
        }
        let context = self.runtime.context();
        let start = Instant::now();
        while context.pending_tasks() > 0 && start.elapsed() < CLOSE_DEADLINE {
            let _ = context.iteration();
            std::thread::sleep(PUMP_STEP);
        }
    }
}

/// Notify names of one widget in emission order, taken in batches.
pub struct Notes(NameLog);

impl Notes {
    pub fn watch(widget: &WidgetState) -> Self {
        Self(NameLog::watch_widget(widget))
    }

    /// The names recorded since the last take, as the probes print them: "[a,b]".
    pub fn take(&self) -> String {
        let names = self.0.names();
        self.0.clear();
        format!("[{}]", names.join(","))
    }
}
