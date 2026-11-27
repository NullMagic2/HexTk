//! Module: hex_toolkit.tests.verify_gtk.r02.window_lifecycle
//! Purpose: Sweep the GtkWindow members with open lifecycle checks (mnemonics, keys,
//! accelerator groups, default, focus, icons, sizes, geometry, user reference, screen, startup
//! id, wmclass, iconify, group, construct-only type) through unrealized, mapped, hidden and
//! destroyed states.
//! Created: 2026-11-26
//! Architecture: Each row is a fresh 100x80 toplevel with a shown button child, one member
//! call, the result and notify names, as V/probes/gtk2-r02/window_lifecycle.c prints GTK's
//! (probes/window_lifecycle.out). Native-only members have no unrealized rows.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_r02_support::{
    ICON_FILE, WindowState, flag, native_read, pixels, place, tag, tagged,
};
use crate::sweep::{Notes, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{
    ACCEL_ALT, ACCEL_CONTROL, AcceleratorClosure, AcceleratorFlags, AcceleratorGroup,
    AcceleratorKey, AcceleratorPolicy, accel_groups_activate,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::gdk_window::GdkGeometryHints;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowPropertyValue, WindowType};
use hex_toolkit::window_group::WindowGroup;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/window_lifecycle.out");
const KEY_FIELDS: usize = 2;
const KEY_Z: u32 = 0x07a;
const KEY_Q: u32 = 0x071;
/// The Xvfb keycode of "z" in the default us layout, as the probe's event.
const KEYCODE_Z: u16 = 52;
/// The probe spins 400 ms after an activation: GtkButton's activate clicks after its
/// activate timeout.
const ACTIVATE_SETTLE: Duration = Duration::from_millis(400);
const SIZE_SETTLE: Duration = Duration::from_millis(60);
const MISSING_FILE: &str = "/nonexistent/r02.png";
/// Members HexTk exposes only on the realized window's adapter; no unrealized rows.
const NATIVE_ONLY: [&str; 5] = [
    "resize",
    "resize_to_geometry",
    "resize_to_geometry big",
    "parse_geometry",
    "iconify",
];
/// Open row (ignored test): iconify of a withdrawn window leaves GDK's cached ICONIFIED flag
/// unset (gtk-k02 withdrawn_window_iconify_sets_the_iconified_state_like_gtk, window.rs).
const OPEN_ROWS: [(WindowState, &str); 1] = [(WindowState::Hidden, "iconify")];
/// Terminal destroy: a destroyed window refuses accelerator groups, icons, geometry, sizes and
/// screens (GTK keeps acting on the disposed window). Its native members have no adapter.
const DESTROYED: [(&str, &str); 16] = [
    ("set_icon", "null 0|[]"),
    ("set_icon same", "null 0|[]"),
    ("set_icon null", "null 0|[]"),
    ("set_icon_list", "null 0|[]"),
    ("set_icon_list empty", "null 0|[]"),
    ("set_icon_from_file", "false null 0|[]"),
    ("set_icon_from_file missing", "false error null 0|[]"),
    ("resize", "error|[]"),
    ("resize_to_geometry", "error|[]"),
    ("resize_to_geometry big", "error|[]"),
    ("parse_geometry", "error|[]"),
    ("set_default_geometry", "100,80|[]"),
    ("set_default_size", "100,80|[]"),
    ("iconify", "00|[]"),
    ("get_group", "false default|[]"),
    ("set_has_user_ref_count", "false|[]"),
];

struct Ctx<'a> {
    scene: &'a Scene,
    window: Window,
    window_tag: String,
    button: Button,
    button_tag: String,
    clicks: Rc<Cell<u32>>,
    notes: &'a Notes,
}

impl Ctx<'_> {
    fn icon_state(&self) -> String {
        let icon = if self.window.get_icon().is_some() {
            "pixbuf"
        } else {
            "null"
        };
        format!("{icon} {}", self.window.get_icon_list().len())
    }

    fn activated(&self, result: bool) -> String {
        self.scene.settle_for(ACTIVATE_SETTLE);
        format!("{result} {}", self.clicks.get())
    }

    fn default_size(&self) -> String {
        let size = self.window.default_size();
        format!("{},{}", size.width, size.height)
    }

    fn size(&self) -> String {
        self.scene.settle_for(SIZE_SETTLE);
        native_read(
            self.scene,
            &self.window,
            |n| async move { n.get_size().await },
            |s| format!("{},{}", s.0 as i32, s.1 as i32),
        )
    }
}

fn key_event(keyval: u32, keycode: u16, state: u32) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state,
            keyval,
            hardware_keycode: keycode,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    event
}

/// A group with Ctrl+Q connected to a closure counting its activations.
fn counting_group(count: &Rc<Cell<u32>>) -> AcceleratorGroup {
    let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    let sink = count.clone();
    let closure = AcceleratorClosure::new(move |_| {
        sink.set(sink.get() + 1);
        true
    });
    let key = AcceleratorKey {
        keyval: KEY_Q,
        modifiers: ACCEL_CONTROL,
    };
    group
        .connect(key, AcceleratorFlags::from_bits(0).unwrap(), &closure)
        .unwrap();
    group
}

fn activate_group(window: &Window) -> bool {
    let key = AcceleratorKey {
        keyval: KEY_Q,
        modifiers: ACCEL_CONTROL,
    };
    accel_groups_activate(
        &window.accelerator_target(),
        key,
        &window.accelerator_policy(),
    )
}

type Run = fn(&Ctx) -> String;

fn cases() -> Vec<(&'static str, Run)> {
    vec![
        ("mnemonic_activate", |c| {
            let _ = c.window.add_mnemonic(KEY_Z, c.button.widget());
            let result = c.window.mnemonic_activate(KEY_Z, ACCEL_ALT);
            c.activated(result.unwrap_or(false))
        }),
        ("remove_mnemonic", |c| {
            let _ = c.window.add_mnemonic(KEY_Z, c.button.widget());
            c.window.remove_mnemonic(KEY_Z, c.button.widget());
            let result = c.window.mnemonic_activate(KEY_Z, ACCEL_ALT);
            c.activated(result.unwrap_or(false))
        }),
        ("activate_key", |c| {
            let _ = c.window.add_mnemonic(KEY_Z, c.button.widget());
            let result = c
                .window
                .activate_key(&key_event(KEY_Z, KEYCODE_Z, ACCEL_ALT));
            c.activated(result.unwrap_or(false))
        }),
        ("add_accel_group", |c| {
            let count = Rc::new(Cell::new(0));
            let group = counting_group(&count);
            let _ = c.window.add_accel_group(&group);
            format!("{} {}", activate_group(&c.window), count.get())
        }),
        ("remove_accel_group", |c| {
            let count = Rc::new(Cell::new(0));
            let group = counting_group(&count);
            let _ = c.window.add_accel_group(&group);
            let _ = c.window.remove_accel_group(&group);
            format!("{} {}", activate_group(&c.window), count.get())
        }),
        ("set_default", |c| {
            let _ = c.button.widget().set_can_default(true);
            let _ = c.window.set_default_button(Some(&c.button));
            match c.window.get_default_button() {
                Some(b) if tagged(b.widget(), &c.button_tag) => "button",
                Some(_) => "other",
                None => "null",
            }
            .to_owned()
        }),
        ("set_focus", |c| {
            let _ = c
                .window
                .set_focus(Some(&OwnedWidget::new(c.button.clone())));
            match c.window.get_focus().map(|f| f.widget_state()) {
                Some(f) if tagged(&f, &c.button_tag) => "button",
                Some(_) => "other",
                None => "null",
            }
            .to_owned()
        }),
        ("set_icon", |c| {
            let _ = wait(c.scene, c.window.set_icon(Some(pixels(16))));
            c.icon_state()
        }),
        ("set_icon same", |c| {
            let image = pixels(16);
            let _ = wait(c.scene, c.window.set_icon(Some(image.clone())));
            c.notes.take();
            let _ = wait(c.scene, c.window.set_icon(Some(image)));
            c.icon_state()
        }),
        ("set_icon null", |c| {
            let _ = wait(c.scene, c.window.set_icon(Some(pixels(16))));
            c.notes.take();
            let _ = wait(c.scene, c.window.set_icon(None));
            c.icon_state()
        }),
        ("set_icon_list", |c| {
            let _ = wait(c.scene, c.window.set_icon_list(&[pixels(16), pixels(32)]));
            c.icon_state()
        }),
        ("set_icon_list empty", |c| {
            let _ = wait(c.scene, c.window.set_icon_list(&[pixels(16)]));
            c.notes.take();
            let _ = wait(c.scene, c.window.set_icon_list(&[]));
            c.icon_state()
        }),
        ("set_icon_from_file", |c| {
            let result = wait(c.scene, c.window.set_icon_from_file(Path::new(ICON_FILE)));
            format!("{} {}", result.is_ok(), c.icon_state())
        }),
        ("set_icon_from_file missing", |c| {
            let result = wait(
                c.scene,
                c.window.set_icon_from_file(Path::new(MISSING_FILE)),
            );
            let error = if result.is_err() { "error" } else { "noerror" };
            format!("{} {error} {}", result.is_ok(), c.icon_state())
        }),
        ("resize", |c| match c.window.native_adapter() {
            Some(n) => {
                let _ = wait(c.scene, n.resize(150.0, 120.0));
                c.size()
            }
            None => "error".to_owned(),
        }),
        ("resize_to_geometry", |c| match c.window.native_adapter() {
            Some(n) => {
                let _ = wait(c.scene, n.resize_to_geometry(30, 20));
                c.size()
            }
            None => "error".to_owned(),
        }),
        ("resize_to_geometry big", |c| {
            match c.window.native_adapter() {
                Some(n) => {
                    let _ = wait(c.scene, n.resize_to_geometry(300, 200));
                    c.size()
                }
                None => "error".to_owned(),
            }
        }),
        ("set_default_size", |c| {
            let _ = c.window.set_default_size(120, 90);
            c.default_size()
        }),
        ("parse_geometry", |c| {
            if c.window.native_adapter().is_none() {
                return "error".to_owned();
            }
            let parsed = c.window.parse_geometry("200x150+10+20");
            c.scene.settle_for(SIZE_SETTLE);
            let position = native_read(
                c.scene,
                &c.window,
                |n| async move { n.get_position().await },
                |p| format!("{},{}", p.0 as i32, p.1 as i32),
            );
            format!("{parsed} {} {position}", c.default_size())
        }),
        ("set_default_geometry", |c| {
            let _ = c.window.set_default_geometry(70, 60);
            c.default_size()
        }),
        ("set_has_user_ref_count", |c| {
            c.window.set_has_user_ref_count(false);
            let listed = c.window.environment().list_toplevels();
            flag(
                listed
                    .iter()
                    .any(|other| tagged(&other.widget(), &c.window_tag)),
            )
        }),
        ("set_screen", |c| {
            let screen = c.scene.window();
            screen.widget().realize().unwrap();
            let target = screen.get_screen().expect("a realized window has a screen");
            screen.widget().destroy();
            let _ = wait(c.scene, c.window.set_screen(&target));
            if c.window.get_screen().is_some() {
                "default"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("set_startup_id", |c| {
            let _ = wait(c.scene, c.window.set_startup_id(Some("r02-id")));
            "-".to_owned()
        }),
        ("startup-id property", |c| {
            let value = WindowPropertyValue::Text(Some("r02-prop".into()));
            let _ = wait(c.scene, c.window.set_property_async("startup-id", value));
            "-".to_owned()
        }),
        ("type property", |c| {
            let value = WindowPropertyValue::Type(WindowType::Popup);
            let _ = c.window.set_property("type", value);
            match c.window.get_window_type() {
                WindowType::Toplevel => "toplevel",
                WindowType::Popup => "popup",
            }
            .to_owned()
        }),
        ("set_wmclass", |c| {
            let _ = c.window.set_wmclass(Some("n"), Some("c"));
            "-".to_owned()
        }),
        ("iconify", |c| {
            let Some(native) = c.window.native_adapter() else {
                return "00".to_owned();
            };
            let _ = wait(c.scene, native.iconify());
            c.scene.settle_for(SIZE_SETTLE);
            let flags = native.native_window().get_cached_state_flags();
            let iconified = flags & hex_toolkit::gdk_window::GDK_WINDOW_STATE_ICONIFIED != 0;
            format!(
                "{}{}",
                u8::from(c.window.widget().get_mapped()),
                u8::from(iconified)
            )
        }),
        ("get_group", |c| {
            let group = WindowGroup::new();
            let _ = group.add_window(&c.window);
            let own = if c.window.get_group().same_group(&group) {
                "own"
            } else {
                "default"
            };
            format!("{} {own}", c.window.has_group())
        }),
    ]
}

const STATES: [WindowState; 4] = [
    WindowState::Unrealized,
    WindowState::Mapped,
    WindowState::Hidden,
    WindowState::Destroyed,
];

fn sweep_cases(title: &'static str, names: &'static [&'static str]) {
    sweep_cases_open(title, names, false);
}

/// Runs the named cases whose open-row status is the open flag.
fn sweep_cases_open(title: &'static str, names: &'static [&'static str], open: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for (name, run) in cases().into_iter().filter(|(n, _)| names.contains(n)) {
                if (NATIVE_ONLY.contains(&name) && state == WindowState::Unrealized)
                    || OPEN_ROWS.contains(&(state, name)) != open
                {
                    continue;
                }
                let window = scene.window();
                let window_tag = tag(&window.widget());
                let button = Button::new("b");
                let button_tag = tag(button.widget());
                let clicks = Rc::new(Cell::new(0));
                let sink = clicks.clone();
                button
                    .connect_clicked(move |_| sink.set(sink.get() + 1))
                    .unwrap();
                window
                    .set_child(Some(&OwnedWidget::new(button.clone())))
                    .unwrap();
                button.widget().show().unwrap();
                place(&scene, &window, state);
                let notes = Notes::watch(&window.widget());
                let ctx = Ctx {
                    scene: &scene,
                    window,
                    window_tag,
                    button,
                    button_tag,
                    clicks,
                    notes: &notes,
                };
                let value = run(&ctx);
                let got = format!("{value}|{}", notes.take());
                let mut want = table.want(&format!("{}|{name}", state.label())).to_owned();
                if state.destroyed() {
                    if let Some((_, row)) = DESTROYED.iter().find(|(n, _)| *n == name) {
                        want = (*row).to_owned();
                    }
                }
                sweep.check(name, state.label(), got.as_str(), want.as_str());
                ctx.window.widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn window_mnemonics_and_key_activation_work_only_on_a_mapped_window_like_gtk() {
    sweep_cases(
        "window mnemonics and keys",
        &["mnemonic_activate", "remove_mnemonic", "activate_key"],
    );
}

#[test]
fn window_accelerator_groups_default_and_focus_follow_gtk_in_every_state() {
    sweep_cases(
        "window accelerator groups, default and focus",
        &[
            "add_accel_group",
            "remove_accel_group",
            "set_default",
            "set_focus",
        ],
    );
}

#[test]
fn window_single_icons_replace_notify_and_end_with_destroy_like_gtk() {
    sweep_cases(
        "window single icons",
        &["set_icon", "set_icon same", "set_icon null"],
    );
}

#[test]
fn window_icon_lists_and_icon_files_load_notify_and_end_with_destroy_like_gtk() {
    sweep_cases(
        "window icon lists and files",
        &[
            "set_icon_list",
            "set_icon_list empty",
            "set_icon_from_file",
            "set_icon_from_file missing",
        ],
    );
}

#[test]
fn window_sizes_geometry_and_iconify_follow_gtk_in_every_state() {
    sweep_cases(
        "window sizes and geometry",
        &[
            "resize",
            "resize_to_geometry",
            "resize_to_geometry big",
            "parse_geometry",
            "set_default_geometry",
            "set_default_size",
            "iconify",
        ],
    );
}

#[test]
#[ignore = "open: iconify of a withdrawn window leaves GDK's cached ICONIFIED flag unset (window.rs, as gtk-k02's ignored withdrawn iconify test)"]
fn withdrawn_window_iconify_reads_iconified_like_gtk() {
    sweep_cases_open("withdrawn iconify", &["iconify"], true);
}

#[test]
fn window_user_reference_screen_and_group_members_follow_gtk_in_every_state() {
    sweep_cases(
        "window user reference, screen and group",
        &["set_has_user_ref_count", "set_screen", "get_group"],
    );
}

#[test]
fn window_startup_id_wmclass_and_construct_only_type_notify_nothing_like_gtk() {
    sweep_cases(
        "window startup id, wmclass and type",
        &[
            "set_startup_id",
            "startup-id property",
            "type property",
            "set_wmclass",
        ],
    );
}

const GEOMETRY: &str = include_str!("probes/window_geometry.out");
/// Terminal destroy: a destroyed window has no adapter for hints or sizes (GTK stores the
/// hints and reads the disposed window's last size).
const DESTROYED_GEOMETRY: &str = "error";

type Hints = fn() -> GdkGeometryHints;

fn geometry_cases() -> Vec<(&'static str, Hints, Option<(i32, i32)>)> {
    vec![
        (
            "min 200x150",
            || GdkGeometryHints {
                minimum: Some((200, 150)),
                ..GdkGeometryHints::default()
            },
            None,
        ),
        (
            "max 60x50",
            || GdkGeometryHints {
                maximum: Some((60, 50)),
                ..GdkGeometryHints::default()
            },
            None,
        ),
        ("no hints", GdkGeometryHints::default, None),
        (
            "base 10x20 inc 7x5 then resize_to_geometry 20 30",
            || GdkGeometryHints {
                base: Some((10, 20)),
                increments: Some((7, 5)),
                ..GdkGeometryHints::default()
            },
            Some((20, 30)),
        ),
        (
            "min 200x150 then resize_to_geometry 300 200",
            || GdkGeometryHints {
                minimum: Some((200, 150)),
                ..GdkGeometryHints::default()
            },
            Some((300, 200)),
        ),
    ]
}

/// Open rows (ignored test): GTK clamps and rounds its own configure request to the hints;
/// HexTk only publishes WM_NORMAL_HINTS and keeps the size (window.rs, the other job's file).
const OPEN_GEOMETRY: [&str; 4] = [
    "min 200x150",
    "max 60x50",
    "base 10x20 inc 7x5 then resize_to_geometry 20 30",
    "min 200x150 then resize_to_geometry 300 200",
];

#[test]
fn empty_geometry_hints_keep_the_size_and_destroyed_windows_refuse_hints_like_gtk() {
    sweep_geometry("geometry hints", false);
}

#[test]
#[ignore = "open: GTK clamps and rounds a mapped or withdrawn window to its geometry hints without a window manager; HexTk only publishes the hints and keeps 100x80 (window.rs)"]
fn geometry_hints_clamp_and_round_the_size_while_resize_to_geometry_does_nothing_like_gtk() {
    sweep_geometry("geometry hints open rows", true);
}

fn sweep_geometry(title: &'static str, open: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(GEOMETRY, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in [
            WindowState::Mapped,
            WindowState::Hidden,
            WindowState::Destroyed,
        ] {
            for (name, hints, resize) in geometry_cases() {
                if OPEN_GEOMETRY.contains(&name) != open && !state.destroyed() {
                    continue;
                }
                if open && state.destroyed() {
                    continue;
                }
                let window = scene.window();
                place(&scene, &window, state);
                let got = match window.native_adapter() {
                    Some(native) => {
                        let _ = wait(&scene, native.set_geometry_hints(hints()));
                        if let Some((width, height)) = resize {
                            scene.settle_for(Duration::from_millis(30));
                            let _ = wait(&scene, native.resize_to_geometry(width, height));
                        }
                        scene.settle_for(SIZE_SETTLE);
                        native_read(
                            &scene,
                            &window,
                            |n| async move { n.get_size().await },
                            |s| format!("{},{}", s.0 as i32, s.1 as i32),
                        )
                    }
                    None => DESTROYED_GEOMETRY.to_owned(),
                };
                let want = if state.destroyed() {
                    DESTROYED_GEOMETRY
                } else {
                    table.want(&format!("{}|{name}", state.label()))
                };
                sweep.check(name, state.label(), got.as_str(), want);
                window.widget().destroy();
            }
        }
        sweep.finish();
    });
}
