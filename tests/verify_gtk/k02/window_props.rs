//! Module: hex_toolkit.tests.verify_gtk.k02.window_props
//! Purpose: Sweep the GtkWindow properties and their getters and setters through every window
//! phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row places a fresh scene toplevel in a phase, reads the default, sets a
//! new value and sets it again, recording the read-back value and the notify names of each
//! step (probes/window_props.out from V/probes/gtk-k02/window_props.c). Members HexTk keeps on
//! the realized window's native adapter have no unrealized rows (see NATIVE_ONLY).

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::{flag, or_error, place_window, present, text, wait};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::ACCEL_CONTROL;
use hex_toolkit::gdk_window::{GdkGravity, GdkWindowTypeHint};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::window::{Window, WindowNative, WindowPosition, WindowType};

const TABLE: &str = include_str!("probes/window_props.out");
const KEY_FIELDS: usize = 3;
const TITLE: &str = "T1";
const ROLE: &str = "r1";
const ICON_NAME: &str = "hextk-probe-icon";
const DEFAULT_WIDTH: i32 = 120;
const DEFAULT_HEIGHT: i32 = 90;
const OPACITY: f64 = 0.5;
/// Members HexTk exposes only on the realized window's adapter (WindowNative); an unrealized
/// window has no adapter, so their unrealized rows are not part of the sweep.
const NATIVE_ONLY: [&str; 9] = [
    "focus-on-map",
    "hide-titlebar-when-maximized",
    "gravity",
    "type-hint",
    "role",
    "urgency-hint",
    "skip-taskbar-hint",
    "skip-pager-hint",
    "opacity",
];

struct Ctx<'a> {
    scene: &'a Scene,
    window: &'a Window,
    peer: &'a Window,
    attach: &'a WidgetState,
}

impl Ctx<'_> {
    fn native(&self) -> Option<WindowNative> {
        self.window.native_adapter()
    }
}

/// Reads through the realized window's adapter; "error" without one or on failure.
macro_rules! native_get {
    ($ctx:expr, $method:ident, $show:expr) => {
        match $ctx.native() {
            Some(native) => or_error(wait($ctx.scene, native.$method()), $show),
            None => "error".to_owned(),
        }
    };
}

/// Writes through the realized window's adapter; nothing without one.
macro_rules! native_set {
    ($ctx:expr, $method:ident ( $($arg:expr),* )) => {
        if let Some(native) = $ctx.native() {
            let _ = wait($ctx.scene, native.$method($($arg),*));
        }
    };
}

type Get = fn(&Ctx) -> String;
type Set = fn(&Ctx);

struct Prop {
    name: &'static str,
    get: Get,
    set: Option<Set>,
}

fn gravity_nick(gravity: GdkGravity) -> String {
    match gravity {
        GdkGravity::NorthWest => "north-west",
        GdkGravity::SouthEast => "south-east",
        _ => "other",
    }
    .to_owned()
}

fn hint_nick(hint: GdkWindowTypeHint) -> String {
    match hint {
        GdkWindowTypeHint::Normal => "normal",
        GdkWindowTypeHint::Dialog => "dialog",
        _ => "other",
    }
    .to_owned()
}

fn position_nick(position: WindowPosition) -> String {
    match position {
        WindowPosition::None => "none",
        WindowPosition::Center => "center",
        _ => "other",
    }
    .to_owned()
}

fn props() -> Vec<Prop> {
    vec![
        Prop {
            name: "title",
            get: |c| text(c.window.title()),
            set: Some(|c| {
                let _ = c.window.set_title(Some(TITLE));
            }),
        },
        Prop {
            name: "resizable",
            get: |c| flag(c.window.resizable()),
            set: Some(|c| c.window.set_resizable(false)),
        },
        Prop {
            name: "deletable",
            get: |c| flag(c.window.deletable()),
            set: Some(|c| c.window.set_deletable(false)),
        },
        Prop {
            name: "accept-focus",
            get: |c| flag(c.window.accept_focus()),
            set: Some(|c| c.window.set_accept_focus(false)),
        },
        Prop {
            name: "decorated",
            get: |c| flag(c.window.get_decorated()),
            set: Some(|c| {
                let _ = c.window.request_decorated(false);
            }),
        },
        Prop {
            name: "modal",
            get: |c| flag(c.window.get_modal()),
            set: Some(|c| {
                let _ = c.window.set_modal(true);
            }),
        },
        Prop {
            name: "default-width",
            get: |c| c.window.default_size().width.to_string(),
            set: Some(|c| {
                let _ = c.window.set_default_width(DEFAULT_WIDTH);
            }),
        },
        Prop {
            name: "default-height",
            get: |c| c.window.default_size().height.to_string(),
            set: Some(|c| {
                let _ = c.window.set_default_height(DEFAULT_HEIGHT);
            }),
        },
        Prop {
            name: "destroy-with-parent",
            get: |c| flag(c.window.destroy_with_parent()),
            set: Some(|c| c.window.set_destroy_with_parent(true)),
        },
        Prop {
            name: "focus-visible",
            get: |c| flag(c.window.get_focus_visible()),
            set: Some(|c| {
                let _ = c.window.set_focus_visible(false);
            }),
        },
        Prop {
            name: "mnemonics-visible",
            get: |c| flag(c.window.get_mnemonics_visible()),
            set: Some(|c| {
                let _ = c.window.set_mnemonics_visible(true);
            }),
        },
        Prop {
            name: "focus-on-map",
            get: |c| flag(c.window.get_focus_on_map()),
            set: Some(|c| native_set!(c, set_focus_on_map(false))),
        },
        Prop {
            name: "hide-titlebar-when-maximized",
            get: |c| flag(c.window.get_hide_titlebar_when_maximized()),
            set: Some(|c| native_set!(c, set_hide_titlebar_when_maximized(true))),
        },
        Prop {
            name: "window-position",
            get: |c| position_nick(c.window.get_position_policy()),
            set: Some(|c| {
                let _ = c.window.set_position(WindowPosition::Center);
            }),
        },
        Prop {
            name: "icon-name",
            get: |c| text(c.window.get_icon_name()),
            set: Some(|c| {
                let _ = wait(c.scene, c.window.set_icon_name(Some(ICON_NAME)));
            }),
        },
        Prop {
            name: "gravity",
            get: |c| gravity_nick(c.window.get_gravity()),
            set: Some(|c| native_set!(c, set_gravity(GdkGravity::SouthEast))),
        },
        Prop {
            name: "type-hint",
            get: |c| native_get!(c, get_type_hint, hint_nick),
            set: Some(|c| native_set!(c, set_type_hint(GdkWindowTypeHint::Dialog))),
        },
        Prop {
            name: "role",
            get: |c| native_get!(c, get_role, text),
            set: Some(|c| native_set!(c, set_role(Some(ROLE)))),
        },
        Prop {
            name: "urgency-hint",
            get: |c| native_get!(c, get_urgency_hint, flag),
            set: Some(|c| native_set!(c, set_urgency_hint(true))),
        },
        Prop {
            name: "skip-taskbar-hint",
            get: |c| native_get!(c, get_skip_taskbar_hint, flag),
            set: Some(|c| native_set!(c, set_skip_taskbar_hint(true))),
        },
        Prop {
            name: "skip-pager-hint",
            get: |c| native_get!(c, get_skip_pager_hint, flag),
            set: Some(|c| native_set!(c, set_skip_pager_hint(true))),
        },
        Prop {
            name: "opacity",
            get: |c| native_get!(c, get_opacity, |v| format!("{v:.3}")),
            set: Some(|c| native_set!(c, set_opacity(OPACITY))),
        },
        Prop {
            name: "has-resize-grip",
            get: |c| flag(c.window.get_has_resize_grip()),
            set: Some(|c| c.window.set_has_resize_grip(true)),
        },
        Prop {
            name: "resize-grip-visible",
            get: |c| flag(c.window.resize_grip_is_visible()),
            set: None,
        },
        Prop {
            name: "mnemonic-modifier",
            get: |c| format!("{:#x}", c.window.mnemonic_modifier()),
            set: Some(|c| {
                let _ = c.window.set_mnemonic_modifier(ACCEL_CONTROL);
            }),
        },
        Prop {
            name: "transient-for",
            get: |c| present(c.window.transient_for(), "peer"),
            set: Some(|c| {
                let _ = c.window.set_transient_for(Some(c.peer));
            }),
        },
        Prop {
            name: "attached-to",
            get: |c| present(c.window.get_attached_to(), "widget"),
            set: Some(|c| {
                let _ = c.window.set_attached_to(Some(c.attach));
            }),
        },
        Prop {
            name: "type",
            get: |c| match c.window.get_window_type() {
                WindowType::Toplevel => "toplevel".to_owned(),
                WindowType::Popup => "popup".to_owned(),
            },
            set: None,
        },
        Prop {
            name: "is-active",
            get: |c| flag(c.window.is_active()),
            set: None,
        },
        Prop {
            name: "has-toplevel-focus",
            get: |c| flag(c.window.has_toplevel_focus()),
            set: None,
        },
        Prop {
            name: "is-maximized",
            get: |c| flag(c.window.is_maximized()),
            set: None,
        },
        Prop {
            name: "application",
            get: |c| present(c.window.get_application(), "app"),
            set: None,
        },
        Prop {
            name: "has-group",
            get: |c| flag(c.window.has_group()),
            set: None,
        },
        Prop {
            name: "titlebar",
            get: |c| present(c.window.titlebar(), "widget"),
            set: None,
        },
        Prop {
            name: "default-widget",
            get: |c| present(c.window.get_default_widget(), "widget"),
            set: None,
        },
        Prop {
            name: "focus",
            get: |c| present(c.window.get_focus(), "widget"),
            set: None,
        },
        Prop {
            name: "screen",
            get: |c| {
                let default = c.scene.runtime().window_environment().default_screen();
                match (c.window.get_screen(), default) {
                    (Some(screen), Some(default)) if screen.identity() == default.identity() => {
                        "default".to_owned()
                    }
                    _ => "other".to_owned(),
                }
            },
            set: None,
        },
    ]
}

/// Sweeps the named properties through every phase against the probe rows.
fn sweep_props(title: &str, names: &'static [&'static str]) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let peer = scene.window();
        let attach = WidgetState::new();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::ALL {
            for prop in props()
                .into_iter()
                .filter(|prop| names.contains(&prop.name))
            {
                if phase == Phase::Unrealized && NATIVE_ONLY.contains(&prop.name) {
                    continue;
                }
                let window = scene.window();
                place_window(&scene, &window, phase);
                let ctx = Ctx {
                    scene: &scene,
                    window: &window,
                    peer: &peer,
                    attach: &attach,
                };
                let notes = Notes::watch(&window.widget());
                let mut rows = vec![("default", format!("{}|[]", (prop.get)(&ctx)))];
                if let Some(set) = prop.set {
                    for step in ["set", "same"] {
                        set(&ctx);
                        rows.push((step, format!("{}|{}", (prop.get)(&ctx), notes.take())));
                    }
                }
                for (step, got) in rows {
                    let want = expected(&table, phase, prop.name, step);
                    sweep.check(&format!("{} {step}", prop.name), phase.label(), got, want);
                }
                window.widget().destroy();
            }
        }
        peer.widget().destroy();
        sweep.finish();
    });
}

/// GTK's row, or HexTk's terminal-destroy row: a refused write keeps the default and
/// notifies nothing; a retired adapter answers no read.
fn expected(table: &ProbeTable, phase: Phase, name: &str, step: &str) -> String {
    let gtk = table.want(&format!("{}|{name}|{step}", phase.label()));
    if phase != Phase::Destroyed {
        return gtk.to_owned();
    }
    if DESTROYED_RETIRED.contains(&name) {
        return "error|[]".to_owned();
    }
    if DESTROYED_REFUSED.contains(&name) && step != "default" {
        let default = table.want(&format!("{}|{name}|default", phase.label()));
        return default.to_owned();
    }
    gtk.to_owned()
}

/// Writes HexTk refuses on a destroyed window (GTK applies them to the disposed window); added in
/// hex2-h06 (policies), gtk2-r02 (icon name), gtk3-s02 (decorations, mnemonics, parent, position).
const DESTROYED_REFUSED: [&str; 16] = [
    "icon-name",
    "decorated",
    "mnemonics-visible",
    "destroy-with-parent",
    "window-position",
    "title",
    "modal",
    "focus-on-map",
    "hide-titlebar-when-maximized",
    "attached-to",
    "gravity",
    "resizable",
    "deletable",
    "accept-focus",
    "default-width",
    "default-height",
];
/// Members read through the native adapter, which retires with the destroyed window.
const DESTROYED_RETIRED: [&str; 6] = [
    "type-hint",
    "role",
    "urgency-hint",
    "skip-taskbar-hint",
    "skip-pager-hint",
    "opacity",
];

#[test]
fn window_chrome_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_props(
        "window chrome properties",
        &[
            "title",
            "resizable",
            "deletable",
            "accept-focus",
            "decorated",
            "modal",
        ],
    );
}

#[test]
fn window_size_and_parent_properties_round_trip_and_notify_like_gtk() {
    sweep_props(
        "window size and parent properties",
        &[
            "default-width",
            "default-height",
            "destroy-with-parent",
            "transient-for",
            "attached-to",
            "window-position",
        ],
    );
}

#[test]
fn window_focus_and_mnemonic_properties_round_trip_and_notify_like_gtk() {
    sweep_props(
        "window focus properties",
        &["focus-visible", "mnemonics-visible", "mnemonic-modifier"],
    );
}

#[test]
fn window_map_titlebar_and_icon_name_properties_round_trip_and_notify_like_gtk() {
    sweep_props(
        "window map and icon properties",
        &["focus-on-map", "hide-titlebar-when-maximized", "icon-name"],
    );
}

#[test]
fn window_hint_properties_round_trip_and_notify_like_gtk_on_a_realized_window() {
    sweep_props(
        "window hint properties",
        &["gravity", "type-hint", "role", "urgency-hint"],
    );
}

#[test]
fn window_pager_opacity_and_grip_properties_round_trip_and_notify_like_gtk() {
    sweep_props(
        "window pager, opacity and grip properties",
        &[
            "skip-taskbar-hint",
            "skip-pager-hint",
            "opacity",
            "has-resize-grip",
            "resize-grip-visible",
        ],
    );
}

#[test]
fn window_activity_state_reads_like_gtk_in_every_phase() {
    sweep_props(
        "window activity state",
        &[
            "type",
            "is-active",
            "has-toplevel-focus",
            "is-maximized",
            "application",
        ],
    );
}

#[test]
fn window_composition_state_reads_like_gtk_in_every_phase() {
    sweep_props(
        "window composition state",
        &["has-group", "titlebar", "default-widget", "focus", "screen"],
    );
}
