//! Module: hex_toolkit.tests.verify_gtk.r02.window_reads
//! Purpose: Sweep every GtkWindow getter of the r02 cluster over toplevel and popup windows in
//! all five states (unrealized, mapped, hidden, destroyed, destroyed before realize).
//! Created: 2026-11-26
//! Architecture: Each state gets a fresh window; every getter's result is printed the way
//! V/probes/gtk2-r02/window_reads.c prints GTK's (probes/window_reads.out) and compared row by
//! row. Getters HexTk keeps on the realized window's adapter have no rows where no adapter
//! exists (NATIVE_ONLY), as in gtk-k02; destroyed rows follow terminal destroy (DESTROYED).

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_r02_support::{
    WindowState, flag, named, native_read, new_window, nick, place, present, text, type_label,
};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::window::{Window, WindowType};

const TABLE: &str = include_str!("probes/window_reads.out");
const KEY_FIELDS: usize = 2;
/// Members HexTk exposes only on the realized window's adapter (WindowNative): an unrealized
/// window has no adapter, so these rows exist only where the window was realized.
const NATIVE_ONLY: [&str; 7] = [
    "get_type_hint",
    "get_urgency_hint",
    "get_skip_taskbar_hint",
    "get_skip_pager_hint",
    "get_role",
    "get_size",
    "get_position",
];
/// Terminal destroy: a destroyed window has no native adapter, so its native reads fail
/// closed (GTK answers the disposed window's stored values).
const DESTROYED: [(&str, &str); 7] = [
    ("get_type_hint", "error"),
    ("get_urgency_hint", "error"),
    ("get_skip_taskbar_hint", "error"),
    ("get_skip_pager_hint", "error"),
    ("get_role", "error"),
    ("get_size", "error"),
    ("get_position", "error"),
];

type Read = fn(&Scene, &Window) -> String;

fn size_text(size: (f64, f64)) -> String {
    format!("{},{}", size.0 as i32, size.1 as i32)
}

fn chrome_reads() -> Vec<(&'static str, Read)> {
    vec![
        ("get_accept_focus", |_, w| flag(w.accept_focus())),
        ("get_decorated", |_, w| flag(w.get_decorated())),
        ("get_deletable", |_, w| flag(w.deletable())),
        ("get_resizable", |_, w| flag(w.resizable())),
        ("get_modal", |_, w| flag(w.get_modal())),
        ("get_destroy_with_parent", |_, w| {
            flag(w.destroy_with_parent())
        }),
        ("get_focus_on_map", |_, w| flag(w.get_focus_on_map())),
        ("get_focus_visible", |_, w| flag(w.get_focus_visible())),
        ("get_mnemonics_visible", |_, w| {
            flag(w.get_mnemonics_visible())
        }),
        ("get_hide_titlebar_when_maximized", |_, w| {
            flag(w.get_hide_titlebar_when_maximized())
        }),
        ("get_has_resize_grip", |_, w| flag(w.get_has_resize_grip())),
        ("resize_grip_is_visible", |_, w| {
            flag(w.resize_grip_is_visible())
        }),
        ("get_resize_grip_area", |_, w| {
            flag(w.get_resize_grip_area().is_some())
        }),
        ("get_gravity", |_, w| nick(w.get_gravity())),
        ("get_icon_name", |_, w| text(w.get_icon_name())),
        ("get_icon", |_, w| present(w.get_icon(), "pixbuf")),
        ("get_icon_list", |_, w| w.get_icon_list().len().to_string()),
        ("get_titlebar", |_, w| present(w.titlebar(), "widget")),
        ("get_attached_to", |_, w| {
            present(w.get_attached_to(), "widget")
        }),
        ("get_application", |_, w| {
            present(w.get_application(), "app")
        }),
        ("get_default_size", |_, w| {
            let size = w.default_size();
            format!("{},{}", size.width, size.height)
        }),
        ("get_window_type", |_, w| nick(w.get_window_type())),
        ("get_title", |_, w| text(w.title())),
        ("get_opacity", |_, w| {
            format!("{:.3}", w.widget().get_opacity())
        }),
        ("get_mnemonic_modifier", |_, w| {
            format!("{:#x}", w.mnemonic_modifier())
        }),
        ("get_position_policy", |_, w| nick(w.get_position_policy())),
    ]
}

fn state_reads() -> Vec<(&'static str, Read)> {
    vec![
        ("get_type_hint", |s, w| {
            native_read(s, w, |n| async move { n.get_type_hint().await }, nick)
        }),
        ("get_urgency_hint", |s, w| {
            native_read(s, w, |n| async move { n.get_urgency_hint().await }, flag)
        }),
        ("get_skip_taskbar_hint", |s, w| {
            native_read(
                s,
                w,
                |n| async move { n.get_skip_taskbar_hint().await },
                flag,
            )
        }),
        ("get_skip_pager_hint", |s, w| {
            native_read(s, w, |n| async move { n.get_skip_pager_hint().await }, flag)
        }),
        ("get_role", |s, w| {
            native_read(s, w, |n| async move { n.get_role().await }, text)
        }),
        ("get_size", |s, w| {
            native_read(s, w, |n| async move { n.get_size().await }, size_text)
        }),
        ("get_position", |s, w| {
            native_read(s, w, |n| async move { n.get_position().await }, size_text)
        }),
        ("has_group", |_, w| flag(w.has_group())),
        ("get_group", |_, w| {
            let default = w.environment().default_group();
            if w.get_group().same_group(&default) {
                "default"
            } else {
                "own"
            }
            .to_owned()
        }),
        ("has_toplevel_focus", |_, w| flag(w.has_toplevel_focus())),
        ("is_active", |_, w| flag(w.is_active())),
        ("is_maximized", |_, w| flag(w.is_maximized())),
        ("get_screen", |_, w| present(w.get_screen(), "default")),
        ("get_transient_for", |_, w| {
            present(w.transient_for(), "window")
        }),
        ("get_focus", |_, w| present(w.get_focus(), "widget")),
        ("get_default_widget", |_, w| {
            present(w.get_default_widget(), "widget")
        }),
        ("is_toplevel_listed", |_, w| {
            let listed = w.environment().list_toplevels();
            flag(
                listed
                    .iter()
                    .any(|other| same_widget(&other.widget(), &w.widget())),
            )
        }),
    ]
}

/// Toplevels in all five states; popups only where no map is needed (see
/// shown_popup_maps_by_itself_like_gtk).
const STATES: [(WindowType, &[WindowState]); 2] = [
    (WindowType::Toplevel, &WindowState::ALL),
    (
        WindowType::Popup,
        &[WindowState::Unrealized, WindowState::DestroyedEarly],
    ),
];

fn has_adapter_in(state: WindowState) -> bool {
    !matches!(state, WindowState::Unrealized | WindowState::DestroyedEarly)
}

/// Runs the named reads over both window types in every state.
fn sweep_reads(
    title: &'static str,
    reads: fn() -> Vec<(&'static str, Read)>,
    names: &'static [&'static str],
) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (window_type, states) in STATES {
            for state in states.iter().copied() {
                let window = new_window(&scene, window_type);
                place(&scene, &window, state);
                let label = format!("{}-{}", type_label(window_type), state.label());
                for (name, read) in reads().into_iter().filter(|(n, _)| names.contains(n)) {
                    if NATIVE_ONLY.contains(&name) && !has_adapter_in(state) {
                        continue;
                    }
                    let mut want = table.want(&format!("{label}|{name}"));
                    if state.destroyed() {
                        want = named(&DESTROYED, name).unwrap_or(want);
                    }
                    sweep.check(name, &label, read(&scene, &window).as_str(), want);
                }
                window.widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn window_chrome_flag_getters_answer_like_gtk_for_toplevels_and_popups_in_every_state() {
    sweep_reads(
        "window chrome flag getters",
        chrome_reads,
        &[
            "get_accept_focus",
            "get_decorated",
            "get_deletable",
            "get_resizable",
            "get_modal",
            "get_destroy_with_parent",
            "get_focus_on_map",
            "get_focus_visible",
            "get_mnemonics_visible",
            "get_hide_titlebar_when_maximized",
            "get_has_resize_grip",
            "resize_grip_is_visible",
            "get_resize_grip_area",
        ],
    );
}

#[test]
fn window_icon_titlebar_attach_and_application_getters_answer_like_gtk_in_every_state() {
    sweep_reads(
        "window icon and relation getters",
        chrome_reads,
        &[
            "get_icon_name",
            "get_icon",
            "get_icon_list",
            "get_titlebar",
            "get_attached_to",
            "get_application",
            "get_title",
        ],
    );
}

#[test]
fn window_size_type_gravity_and_policy_getters_answer_like_gtk_in_every_state() {
    sweep_reads(
        "window size and type getters",
        chrome_reads,
        &[
            "get_gravity",
            "get_default_size",
            "get_window_type",
            "get_opacity",
            "get_mnemonic_modifier",
            "get_position_policy",
        ],
    );
}

#[test]
fn window_native_hint_size_and_position_getters_answer_like_gtk_where_realized() {
    sweep_reads(
        "window native hint getters",
        state_reads,
        &[
            "get_type_hint",
            "get_urgency_hint",
            "get_skip_taskbar_hint",
            "get_skip_pager_hint",
            "get_role",
            "get_size",
            "get_position",
        ],
    );
}

#[test]
fn window_group_focus_screen_and_toplevel_list_getters_answer_like_gtk_in_every_state() {
    sweep_reads(
        "window group and focus getters",
        state_reads,
        &[
            "has_group",
            "get_group",
            "has_toplevel_focus",
            "is_active",
            "is_maximized",
            "get_screen",
            "get_transient_for",
            "get_focus",
            "get_default_widget",
            "is_toplevel_listed",
        ],
    );
}

#[test]
#[ignore = "open: a shown GTK_WINDOW_POPUP maps by itself in GTK; HexTk realizes popups only through an owner's WindowNative::create_popup, so show leaves it unrealized (window.rs)"]
fn shown_popup_maps_by_itself_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let popup = new_window(&scene, WindowType::Popup);
        popup.widget().show().unwrap();
        let mapped = scene.settle_until(|| popup.widget().get_mapped());
        let mut sweep = Sweep::new("shown popup");
        let want = table.want("popup-mapped|get_window_type");
        sweep.check("mapped", "popup-mapped", mapped, true);
        sweep.check(
            "get_window_type",
            "popup-mapped",
            nick(popup.get_window_type()).as_str(),
            want,
        );
        popup.widget().destroy();
        sweep.finish();
    });
}
