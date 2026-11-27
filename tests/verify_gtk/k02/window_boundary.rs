//! Module: hex_toolkit.tests.verify_gtk.k02.window_boundary
//! Purpose: Sweep GtkWindow members with the inputs GTK guards or clamps, on an unrealized and
//! on a mapped window, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Every case builds a fresh scene toplevel (default size 100x80, one shown
//! button child), applies one input and prints what the window reads back, as
//! V/probes/gtk-k02/window_boundary.c does (probes/window_boundary.out). Size, opacity and role
//! cases go through the realized window's adapter, so they have mapped rows only.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_k02_support::{PHASE_SETTLE, place_window, text, wait};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{ACCEL_ALT, ACCEL_CONTROL};
use hex_toolkit::widget::{Button, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowNative};
use std::time::Duration;

const TABLE: &str = include_str!("probes/window_boundary.out");
const KEY_FIELDS: usize = 2;
/// The probe's settle before reading a size after a resize request.
const SIZE_SETTLE: Duration = Duration::from_millis(60);
const MAPPED_SETTLE: Duration = Duration::from_millis(30);
/// A bit outside GDK_MODIFIER_MASK.
const INVALID_MODIFIER: u32 = 1 << 14;
const KEY_Z: u32 = 0x07a;
const KEY_Q: u32 = 0x071;
/// Open row (ignored test): GTK keeps any can-focus widget as a hidden window's initial focus;
/// HexTk refuses a widget outside the window (WindowError::InvalidFocus).
const OPEN_ROWS: [(Phase, &str); 1] = [(Phase::Unrealized, "set_focus stranger")];

struct Case<'a> {
    scene: &'a Scene,
    window: Window,
    child: Button,
}

impl Case<'_> {
    fn native(&self) -> WindowNative {
        self.window
            .native_adapter()
            .expect("a mapped window has an adapter")
    }

    fn default_size(&self) -> String {
        let size = self.window.default_size();
        format!("{},{}", size.width, size.height)
    }

    fn size(&self) -> String {
        self.scene.settle_for(SIZE_SETTLE);
        let (width, height) = wait(self.scene, self.native().get_size()).unwrap();
        format!("{width},{height}")
    }

    fn child_state(&self) -> WidgetState {
        self.child.widget().clone()
    }

    /// "null", "child", "stranger" or "other", as the probe's who().
    fn who(&self, got: Option<WidgetState>, stranger: Option<&WidgetState>) -> String {
        match got {
            None => "null",
            Some(got) if same_widget(&got, &self.child_state()) => "child",
            Some(got) if stranger.is_some_and(|stranger| same_widget(&got, stranger)) => "stranger",
            Some(_) => "other",
        }
        .to_owned()
    }
}

type Run = fn(&Case) -> String;

fn mnemonic(case: &Case, keyval: u32, modifiers: u32) -> String {
    let activated = case.window.mnemonic_activate(keyval, modifiers);
    i32::from(activated.unwrap_or(false)).to_string()
}

fn cases() -> Vec<(&'static str, bool, Run)> {
    vec![
        ("default_size -2 -5", false, |c| {
            let _ = c.window.set_default_size(-2, -5);
            c.default_size()
        }),
        ("default_size -1 -1", false, |c| {
            let _ = c.window.set_default_size(-1, -1);
            c.default_size()
        }),
        ("default_size 0 0", false, |c| {
            let _ = c.window.set_default_size(0, 0);
            c.default_size()
        }),
        ("resize 0 10", true, |c| {
            let _ = wait(c.scene, c.native().resize(0.0, 10.0));
            c.size()
        }),
        ("resize -5 -5", true, |c| {
            let _ = wait(c.scene, c.native().resize(-5.0, -5.0));
            c.size()
        }),
        ("resize 150 120", true, |c| {
            let _ = wait(c.scene, c.native().resize(150.0, 120.0));
            c.size()
        }),
        ("resize_to_geometry 0 0", true, |c| {
            let _ = wait(c.scene, c.native().resize_to_geometry(0, 0));
            c.size()
        }),
        ("opacity 2", true, |c| opacity(c, 2.0)),
        ("opacity -1", true, |c| opacity(c, -1.0)),
        ("opacity nan", true, |c| opacity(c, f64::NAN)),
        ("role null", true, |c| role(c, None)),
        ("role empty", true, |c| role(c, Some(""))),
        ("mnemonic_modifier invalid", false, |c| {
            let _ = c.window.set_mnemonic_modifier(INVALID_MODIFIER);
            format!("{:#x}", c.window.mnemonic_modifier())
        }),
        ("mnemonic_modifier 0", false, |c| {
            let _ = c.window.set_mnemonic_modifier(0);
            format!("{:#x}", c.window.mnemonic_modifier())
        }),
        ("title empty", false, |c| {
            let _ = c.window.set_title(Some(""));
            format!("[{}]", text(c.window.title()))
        }),
        ("title null", false, |c| {
            let _ = c.window.set_title(Some("x"));
            let _ = c.window.set_title(None);
            text(c.window.title())
        }),
        ("transient_for self", false, |c| {
            let _ = c.window.set_transient_for(Some(&c.window));
            if c.window.transient_for().is_some() {
                "self"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("parse_geometry empty", false, |c| geometry(c, "")),
        ("parse_geometry garbage", false, |c| geometry(c, "garbage")),
        ("parse_geometry size", false, |c| geometry(c, "200x150")),
        ("parse_geometry negative", false, |c| geometry(c, "-10x-20")),
        ("default_geometry -2 -2", false, |c| {
            let _ = c.window.set_default_geometry(-2, -2);
            c.default_size()
        }),
        ("default_geometry 70 60", false, |c| {
            let _ = c.window.set_default_geometry(70, 60);
            c.default_size()
        }),
        ("set_focus stranger", false, |c| {
            let stranger = Button::new("s");
            let _ = c
                .window
                .set_focus(Some(&OwnedWidget::new(stranger.clone())));
            let focus = c.window.get_focus().map(|focus| focus.widget_state());
            c.who(focus, Some(stranger.widget()))
        }),
        ("initial focus", false, |c| {
            let focus = c.window.get_focus().map(|focus| focus.widget_state());
            c.who(focus, None)
        }),
        ("set_default not can-default", false, |c| {
            let _ = c.window.set_default_button(Some(&c.child));
            let default = c.window.get_default_button().map(|b| b.widget().clone());
            c.who(default, None)
        }),
        ("set_default can-default", false, |c| {
            c.child.widget().set_can_default(true).unwrap();
            let _ = c.window.set_default_button(Some(&c.child));
            let default = c.window.get_default_button().map(|b| b.widget().clone());
            c.who(default, None)
        }),
        ("mnemonic_activate unregistered", false, |c| {
            mnemonic(c, KEY_Z, ACCEL_ALT)
        }),
        ("mnemonic_activate wrong modifier", false, |c| {
            c.window.add_mnemonic(KEY_Z, &c.child_state()).unwrap();
            mnemonic(c, KEY_Z, ACCEL_CONTROL)
        }),
        ("mnemonic_activate registered", false, |c| {
            c.window.add_mnemonic(KEY_Z, &c.child_state()).unwrap();
            mnemonic(c, KEY_Z, ACCEL_ALT)
        }),
        ("remove_mnemonic unregistered", false, |c| {
            c.window.remove_mnemonic(KEY_Q, &c.child_state());
            mnemonic(c, KEY_Q, ACCEL_ALT)
        }),
    ]
}

fn opacity(case: &Case, value: f64) -> String {
    let native = case.native();
    let _ = wait(case.scene, native.set_opacity(value));
    format!("{:.3}", wait(case.scene, native.get_opacity()).unwrap())
}

fn role(case: &Case, value: Option<&str>) -> String {
    let native = case.native();
    let _ = wait(case.scene, native.set_role(value));
    text(wait(case.scene, native.get_role()).unwrap())
}

fn geometry(case: &Case, spec: &str) -> String {
    let parsed = case.window.parse_geometry(spec);
    format!("{} {}", i32::from(parsed), case.default_size())
}

/// Runs the cases whose name starts with one of the prefixes and whose open-row status is
/// the open flag.
fn sweep_cases(title: &'static str, prefixes: &'static [&'static str], open: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in [Phase::Unrealized, Phase::Mapped] {
            for (name, mapped_only, run) in cases() {
                if (mapped_only && phase != Phase::Mapped)
                    || OPEN_ROWS.contains(&(phase, name)) != open
                    || !prefixes.iter().any(|prefix| name.starts_with(prefix))
                {
                    continue;
                }
                let window = scene.window();
                let child = Button::new("b");
                window
                    .set_child(Some(&OwnedWidget::new(child.clone())))
                    .unwrap();
                child.widget().show().unwrap();
                place_window(&scene, &window, phase);
                if phase == Phase::Mapped {
                    scene.settle_for(MAPPED_SETTLE - PHASE_SETTLE);
                }
                let case = Case {
                    scene: &scene,
                    window,
                    child,
                };
                let got = run(&case);
                let want = table.want(&format!("{}|{name}", phase.label()));
                sweep.check(name, phase.label(), got.as_str(), want);
                case.window.widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn window_size_and_geometry_inputs_are_guarded_like_gtk() {
    sweep_cases(
        "window size inputs",
        &[
            "default_size",
            "resize",
            "default_geometry",
            "parse_geometry",
        ],
        false,
    );
}

#[test]
fn window_opacity_and_role_inputs_are_clamped_like_gtk() {
    sweep_cases("window opacity and role", &["opacity", "role"], false);
}

#[test]
fn window_title_and_transient_inputs_are_guarded_like_gtk() {
    sweep_cases(
        "window title and transient",
        &["title", "transient_for"],
        false,
    );
}

#[test]
fn window_mnemonic_inputs_are_guarded_like_gtk() {
    sweep_cases("window mnemonics", &["mnemonic", "remove_mnemonic"], false);
}

#[test]
fn window_focus_and_default_inputs_are_guarded_like_gtk() {
    sweep_cases(
        "window focus and default",
        &["set_focus", "initial focus", "set_default"],
        false,
    );
}

#[test]
#[ignore = "open: GTK keeps a stranger as a hidden window's initial focus; HexTk refuses it (OPEN_ROWS)"]
fn hidden_window_keeps_any_can_focus_widget_as_initial_focus_like_gtk() {
    sweep_cases("window boundary open rows", &["set_focus"], true);
}
