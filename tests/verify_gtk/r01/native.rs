//! Module: hex_toolkit.tests.verify_gtk.r01.native
//! Purpose: Sweep the GtkWidget display, screen, visual, clipboard, modifier, pointer, device
//! event, text-context and style-context members through every lifecycle phase.
//! Created: 2026-11-25
//! Architecture: A fresh base widget is placed by the Scene in each phase (plus owner-dropped);
//! each member runs against the scene's display manager, display, keymap and pointer, and the
//! rows are compared with probes/native_more.out from V/probes/gtk2-r01/native_more.c. Rows
//! HexTk answers by its own design are named constants with their reasons.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::gdk_keymap::{GdkKeymap, GdkModifierIntent};
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/native_more.out");
const KEY_FIELDS: usize = 2;
const CLIPBOARD: &str = "CLIPBOARD";
const PRIMARY: &str = "PRIMARY";
/// A widget with no window and no toplevel screen has no display in HexTk (no process-wide
/// default display); GTK answers the default display. The clipboard follows the display.
const DETACHED: [(&str, &str); 1] = [("get_display", "error|")];
/// Terminal destroy also retires a destroyed widget's text and style contexts.
const DESTROYED: [(&str, &str); 4] = [
    ("get_style_context", "error|"),
    ("get_pango_context", "error|"),
    ("create_pango_context", "error|"),
    ("create_pango_layout", "error|"),
];
/// Terminal destroy: display-bound queries of a destroyed widget (its display, root window,
/// compositing, visual, modifier mask, device events and style path) are refused with an error.
const DESTROYED_DISPLAY: [(&str, &str); 17] = [
    ("get_display", "error|"),
    ("get_root_window", "error|"),
    ("is_composited", "error|"),
    ("get_visual", "error|"),
    ("set_visual rgba", "error|[]"),
    ("set_visual null", "error|[]"),
    ("get_modifier_mask primary", "error|"),
    ("get_modifier_mask context", "error|"),
    ("get_modifier_mask extend", "error|"),
    ("get_device_events", "error|"),
    ("set_device_events", "error|[]"),
    ("add_device_events", "error|[]"),
    ("add_device_events same", "error|[]"),
    ("set_device_events zero", "error|[]"),
    ("get_device_enabled", "error|"),
    ("set_device_enabled true", "error|[]"),
    ("get_path", "error|"),
];

fn ok_or_error<T>(
    value: Result<T, impl std::fmt::Debug>,
    show: impl FnOnce(T) -> String,
) -> String {
    value.map_or("error".to_owned(), show)
}

fn rows(scene: &Scene, phase: Phase) -> Vec<(&'static str, String)> {
    let environment = scene.runtime().window_environment();
    let services = environment.native_services().expect("scene services");
    let displays = services.displays.clone();
    let display = displays.get_default_display().expect("default display");
    let screen = displays.get_default_screen().expect("default screen");
    let root = screen.get_root_window().id();
    let system = screen.get_system_visual();
    let rgba = screen.get_rgba_visual().expect("an rgba visual on Xvfb");
    let keymap = wait(scene, GdkKeymap::get_for_display(&display)).unwrap();
    let pointer = display
        .get_default_seat()
        .and_then(|seat| seat.get_pointer())
        .expect("master pointer");
    let widget = WidgetState::new();
    let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
    let notes = Notes::watch(&widget);
    let mut rows = Vec::new();
    let mut row = |member: &'static str, value: String, log: String| {
        rows.push((member, format!("{value}|{log}")));
    };
    let same_display = |w: &WidgetState| {
        ok_or_error(w.get_display(), |d| {
            if d == display.identity() {
                "default"
            } else {
                "other"
            }
            .to_owned()
        })
    };
    row("get_display", same_display(&widget), String::new());
    let screen_of = ok_or_error(widget.get_screen(&displays), |s| match s {
        Some(s) if s.get_root_window().id() == root => "default".to_owned(),
        Some(_) => "other".to_owned(),
        None => "null".to_owned(),
    });
    row("get_screen", screen_of, String::new());
    let root_of = ok_or_error(wait(scene, widget.get_root_window(&display)), |r| {
        if r.id() == root { "root" } else { "other" }.to_owned()
    });
    row("get_root_window", root_of, String::new());
    let settings = ok_or_error(widget.get_settings(&displays), |s| {
        if s.is_some() { "screen" } else { "null" }.to_owned()
    });
    row("get_settings", settings, String::new());
    let composited = ok_or_error(wait(scene, widget.is_composited(&display)), |c| {
        c.to_string()
    });
    row("is_composited", composited, String::new());
    let visual = |w: &WidgetState| {
        ok_or_error(wait(scene, w.get_visual_for_display(&display)), |v| {
            if v.id == system.native_id() {
                "system"
            } else if v.id == rgba.native_id() {
                "rgba"
            } else {
                "other"
            }
            .to_owned()
        })
    };
    row("get_visual", visual(&widget), String::new());
    let _ = wait(scene, widget.set_visual(&display, Some(&rgba)));
    row("set_visual rgba", visual(&widget), notes.take());
    let _ = wait(scene, widget.set_visual(&display, None));
    row("set_visual null", visual(&widget), notes.take());
    let selection = |name: &str| {
        widget
            .get_clipboard(SelectionTarget::new(name).unwrap())
            .map(|clipboard| clipboard.get_selection().name().to_owned())
    };
    let clipboards = match (
        selection(CLIPBOARD),
        selection(CLIPBOARD),
        selection(PRIMARY),
    ) {
        (Ok(first), Ok(second), Ok(primary)) => {
            let same = if first == second { "same" } else { "other" };
            let distinct = if primary != first { "distinct" } else { "same" };
            format!("{same},{distinct}")
        }
        _ => "null,null".to_owned(),
    };
    row("get_clipboard", clipboards, String::new());
    for (member, intent) in [
        (
            "get_modifier_mask primary",
            GdkModifierIntent::PrimaryAccelerator,
        ),
        ("get_modifier_mask context", GdkModifierIntent::ContextMenu),
        (
            "get_modifier_mask extend",
            GdkModifierIntent::ExtendSelection,
        ),
    ] {
        let mask = ok_or_error(widget.get_modifier_mask(&keymap, intent), |m| {
            format!("0x{m:x}")
        });
        row(member, mask, String::new());
    }
    let pointer_at = match wait(scene, widget.get_pointer()) {
        Ok((-1, -1)) | Err(_) => "unset",
        Ok(_) => "position",
    };
    row("get_pointer", pointer_at.to_owned(), String::new());
    notes.take();
    let events = |w: &WidgetState| {
        ok_or_error(w.get_device_events(&pointer), |m| {
            format!("0x{:x}", m.bits())
        })
    };
    row("get_device_events", events(&widget), String::new());
    let _ = widget.set_device_events(&pointer, GdkEventMask::BUTTON_PRESS);
    row("set_device_events", events(&widget), notes.take());
    let _ = wait(
        scene,
        widget.add_device_events(&pointer, GdkEventMask::KEY_PRESS),
    );
    row("add_device_events", events(&widget), notes.take());
    let _ = wait(
        scene,
        widget.add_device_events(&pointer, GdkEventMask::KEY_PRESS),
    );
    row("add_device_events same", events(&widget), notes.take());
    let _ = widget.set_device_events(&pointer, GdkEventMask::default());
    row("set_device_events zero", events(&widget), notes.take());
    let enabled = |w: &WidgetState| ok_or_error(w.get_device_enabled(&pointer), |e| e.to_string());
    row("get_device_enabled", enabled(&widget), String::new());
    let _ = wait(scene, widget.set_device_enabled(&pointer, true));
    row("set_device_enabled true", enabled(&widget), notes.take());
    let context = ok_or_error(widget.get_pango_context(), |_| "same".to_owned());
    row("get_pango_context", context, String::new());
    let fresh = match (widget.create_pango_context(), widget.create_pango_context()) {
        (Ok(_), Ok(_)) => "fresh".to_owned(),
        _ => "error".to_owned(),
    };
    row("create_pango_context", fresh, String::new());
    let layouts = match (
        widget.create_pango_layout(None),
        widget.create_pango_layout(Some("abc")),
    ) {
        (Ok(empty), Ok(text)) => format!("{},{}", empty.text(), text.text()),
        _ => "error".to_owned(),
    };
    row("create_pango_layout", layouts, String::new());
    let style = ok_or_error(widget.get_style_context(), |_| "same".to_owned());
    row("get_style_context", style, String::new());
    let path = ok_or_error(widget.get_path(), |p| p.length().to_string());
    row("get_path", path, String::new());
    rows
}

fn sweep_native(title: &str, members: &'static [&'static str]) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::WITH_OWNER_DROP {
            let destroyed = matches!(phase, Phase::Destroyed | Phase::OwnerDropped);
            for (member, got) in rows(&scene, phase) {
                if !members.contains(&member) {
                    continue;
                }
                let mut want = table
                    .want(&format!("{}|{member}", phase.label()))
                    .to_owned();
                let named = |list: &[(&str, &str)]| {
                    list.iter()
                        .find(|(name, _)| *name == member)
                        .map(|(_, row)| (*row).to_owned())
                };
                if phase == Phase::Unrealized {
                    want = named(&DETACHED).unwrap_or(want);
                }
                if destroyed {
                    want = named(&DESTROYED_DISPLAY)
                        .or_else(|| named(&DESTROYED))
                        .unwrap_or(want);
                }
                sweep.check(member, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn screen_display_visual_and_clipboard_members_answer_like_gtk_in_every_phase() {
    sweep_native(
        "screen, display, visual and clipboard",
        &[
            "get_display",
            "get_screen",
            "get_root_window",
            "get_settings",
            "is_composited",
            "get_visual",
            "set_visual rgba",
            "set_visual null",
            "get_clipboard",
        ],
    );
}

#[test]
fn modifier_pointer_and_device_event_members_answer_like_gtk_in_every_phase() {
    sweep_native(
        "modifier, pointer and device events",
        &[
            "get_modifier_mask primary",
            "get_modifier_mask context",
            "get_modifier_mask extend",
            "get_pointer",
            "get_device_events",
            "set_device_events",
            "add_device_events",
            "add_device_events same",
            "set_device_events zero",
            "get_device_enabled",
            "set_device_enabled true",
        ],
    );
}

#[test]
fn text_and_style_contexts_and_paths_answer_like_gtk_in_every_phase() {
    sweep_native(
        "text and style contexts",
        &[
            "get_pango_context",
            "create_pango_context",
            "create_pango_layout",
            "get_style_context",
            "get_path",
        ],
    );
}
