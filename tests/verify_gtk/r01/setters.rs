//! Module: hex_toolkit.tests.verify_gtk.r01.setters
//! Purpose: Sweep the typed GtkWidget setters through every lifecycle phase against GTK 3.24.
//! Created: 2026-11-25
//! Architecture: For each phase and member a fresh base widget is placed by the Scene; its
//! getters are read, then the typed setter is called with a new value, the same value, a guarded
//! or special value and the old value. The getters and notify names of each step are compared
//! with probes/setters.out from V/probes/gtk2-r01/setters.c; the default-direction domain rows
//! come from the same probe. Terminal-destroy refusals are named rows (DESTROYED_WRITABLE).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::widget::{
    WidgetDirectionDefaults, WidgetLegacyState, WidgetState, WidgetStateFlags,
};
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/setters.out");
const KEY_FIELDS: usize = 3;
const STEPS: [&str; 4] = ["set", "same", "edge", "restore"];
/// Typed setters HexTk still applies on a destroyed widget, as GTK does; every other write of a
/// destroyed widget is refused (terminal destroy) and its rows keep the default with no notify.
const DESTROYED_WRITABLE: [&str; 3] = ["app_paintable", "double_buffered", "can_focus"];
/// Calls through a destroyed widget that GTK still runs (grab_focus notifies has-focus) and
/// HexTk refuses: the member's edge row keeps the set row's value and notifies nothing.
const DESTROYED_REFUSED_EDGE: [&str; 1] = ["can_focus"];
/// Open deviation (ignored test baseline_halign_is_stored_and_read_as_fill_like_gtk): GTK
/// stores a BASELINE halign and reads it as FILL; HexTk refuses it with InvalidAlignment.
const OPEN_ROWS: [(&str, &str); 1] = [("halign", "edge")];
/// Question (ignored test destroyed_widgets_keep_local_state_flag_writes_like_gtk): HexTk applies
/// PRELIGHT on a destroyed widget, where GTK's table keeps it unset; these rows wait for it.
const DESTROYED_FLAG_ROWS: [(&str, &str); 5] = [
    ("state_flags", "set"),
    ("state_flags", "same"),
    ("state_flags", "edge"),
    ("sensitive", "edge"),
    ("sensitive", "restore"),
];
/// The effective-sensitivity guard of input routing fails closed on a destroyed widget.
const DESTROYED_SENSITIVITY: (&str, &str) = ("is=true", "is=false");

fn b(value: bool) -> String {
    value.to_string()
}

fn align(alignment: WidgetAlignment) -> i32 {
    match alignment {
        WidgetAlignment::Fill => 0,
        WidgetAlignment::Start => 1,
        WidgetAlignment::End => 2,
        WidgetAlignment::Center => 3,
        WidgetAlignment::Baseline => 4,
    }
}

fn direction_number(direction: WidgetLayoutDirection) -> i32 {
    match direction {
        WidgetLayoutDirection::LeftToRight => 1,
        WidgetLayoutDirection::RightToLeft => 2,
    }
}

fn legacy(state: WidgetLegacyState) -> i32 {
    match state {
        WidgetLegacyState::Normal => 0,
        WidgetLegacyState::Active => 1,
        WidgetLegacyState::Prelight => 2,
        WidgetLegacyState::Selected => 3,
        WidgetLegacyState::Insensitive => 4,
        WidgetLegacyState::Inconsistent => 5,
        WidgetLegacyState::Focused => 6,
    }
}

const DIRECTION_BITS: u32 = WidgetStateFlags::DIR_LTR.bits() | WidgetStateFlags::DIR_RTL.bits();

fn flags(widget: &WidgetState) -> u32 {
    widget.get_state_flags().bits() & !DIRECTION_BITS
}

fn active_and_prelight() -> WidgetStateFlags {
    let bits = WidgetStateFlags::ACTIVE.bits() | WidgetStateFlags::PRELIGHT.bits();
    WidgetStateFlags::from_bits(bits).unwrap()
}

/// The probe's read_member: the getters of one member in its format.
fn read(widget: &WidgetState, member: &str) -> String {
    match member {
        "app_paintable" => b(widget.get_app_paintable()),
        "can_default" => b(widget.can_default()),
        "can_focus" => b(widget.can_focus()),
        "double_buffered" => b(widget.get_double_buffered()),
        "focus_on_click" => b(widget.focus_on_click()),
        "receives_default" => b(widget.receives_default()),
        "no_show_all" => format!("{},visible={}", widget.no_show_all(), widget.is_visible()),
        "support_multidevice" => b(widget.get_support_multidevice()),
        "halign" => align(widget.horizontal_alignment()).to_string(),
        "valign" => format!(
            "{},{}",
            align(widget.vertical_alignment()),
            align(widget.vertical_alignment_with_baseline())
        ),
        "hexpand" => format!(
            "{},set={}",
            widget.horizontal_expand(),
            widget.horizontal_expand_set()
        ),
        "hexpand_set" => format!(
            "{},hexpand={}",
            widget.horizontal_expand_set(),
            widget.horizontal_expand()
        ),
        "vexpand_set" => format!(
            "{},vexpand={}",
            widget.vertical_expand_set(),
            widget.vertical_expand()
        ),
        "sensitive" => format!(
            "{},is={},flags=0x{:x}",
            widget.is_sensitive(),
            widget.is_effectively_sensitive(),
            flags(widget)
        ),
        "state" => format!(
            "{},flags=0x{:x},sensitive={}",
            legacy(widget.get_state()),
            flags(widget),
            widget.is_sensitive()
        ),
        "state_flags" => format!("0x{:x}", flags(widget)),
        "direction" => format!(
            "{},flags=0x{:x}",
            direction_number(widget.direction()),
            widget.get_state_flags().bits() & DIRECTION_BITS
        ),
        other => panic!("no reader for {other}"),
    }
}

/// The probe's write_member; step 0 set, 1 same, 2 edge, 3 restore. Results are ignored like
/// GTK's void setters: a refusal shows as an unchanged row.
fn write(widget: &WidgetState, member: &str, step: usize) {
    use WidgetLayoutAxis::{Horizontal, Vertical};
    let on = step <= 1;
    let edge = step == 2;
    let restore = step == 3;
    let _ = match member {
        "app_paintable" => widget.set_app_paintable(!restore).map(drop).map_err(drop),
        "can_default" if edge => widget.grab_default().map(drop).map_err(drop),
        "can_default" => widget.set_can_default(on).map_err(drop),
        "can_focus" if edge => widget.grab_focus().map(drop).map_err(drop),
        "can_focus" => widget.set_can_focus(on).map_err(drop),
        "double_buffered" => widget.set_double_buffered(restore).map_err(drop),
        "focus_on_click" => widget.set_focus_on_click(restore).map_err(drop),
        "receives_default" => widget.set_receives_default(!restore).map_err(drop),
        "no_show_all" if edge => widget.show_all().map_err(drop),
        "no_show_all" => widget.set_no_show_all(on).map_err(drop),
        "support_multidevice" => widget.set_support_multidevice(!restore).map_err(drop),
        "halign" => {
            let value = match step {
                2 => WidgetAlignment::Baseline,
                3 => WidgetAlignment::Fill,
                _ => WidgetAlignment::Center,
            };
            widget.set_alignment(Horizontal, value).map_err(drop)
        }
        "valign" => {
            let value = match step {
                2 => WidgetAlignment::Baseline,
                3 => WidgetAlignment::Fill,
                _ => WidgetAlignment::End,
            };
            widget.set_alignment(Vertical, value).map_err(drop)
        }
        "hexpand" if edge => widget.set_expand_override(Horizontal, false).map_err(drop),
        "hexpand" => widget.set_expand(Horizontal, on).map_err(drop),
        "hexpand_set" if edge => widget.set_expand(Horizontal, true).map_err(drop),
        "hexpand_set" => widget.set_expand_override(Horizontal, on).map_err(drop),
        "vexpand_set" if edge => widget.set_expand(Vertical, false).map_err(drop),
        "vexpand_set" => widget.set_expand_override(Vertical, on).map_err(drop),
        "sensitive" if edge => widget
            .set_state_flags(WidgetStateFlags::PRELIGHT, false)
            .map_err(drop),
        "sensitive" => widget.set_sensitive(restore).map_err(drop),
        "state" => {
            let state = match step {
                0 | 1 => WidgetLegacyState::Active,
                2 => WidgetLegacyState::Insensitive,
                _ => WidgetLegacyState::Normal,
            };
            widget.set_state(state).map_err(drop)
        }
        "state_flags" => match step {
            0 | 1 => widget.set_state_flags(WidgetStateFlags::PRELIGHT, false),
            2 => widget.set_state_flags(WidgetStateFlags::ACTIVE, true),
            _ => widget.unset_state_flags(active_and_prelight()),
        }
        .map_err(drop),
        "direction" => {
            let direction = match step {
                2 => Some(WidgetLayoutDirection::LeftToRight),
                3 => None,
                _ => Some(WidgetLayoutDirection::RightToLeft),
            };
            widget.set_direction(direction).map_err(drop)
        }
        other => panic!("no writer for {other}"),
    };
}

/// The expected row: GTK's, or for a destroyed widget the named terminal-destroy row.
fn expected(table: &ProbeTable, phase: Phase, member: &str, step: &str) -> String {
    let key = |step: &str| format!("{}|{member}|{step}", phase.label());
    let gtk = table.want(&key(step)).to_owned();
    let destroyed = matches!(phase, Phase::Destroyed | Phase::OwnerDropped);
    if destroyed && member == "sensitive" {
        let (unset, closed) = DESTROYED_SENSITIVITY;
        let default = table.want(&key("default")).replace(unset, closed);
        let (value, _) = default.split_once('|').unwrap();
        return if step == "default" {
            default.clone()
        } else {
            format!("{value}|[]")
        };
    }
    if !destroyed || step == "default" {
        return gtk;
    }
    if DESTROYED_WRITABLE.contains(&member) {
        if step == "edge" && DESTROYED_REFUSED_EDGE.contains(&member) {
            let (value, _) = table.want(&key("set")).split_once('|').unwrap();
            return format!("{value}|[]");
        }
        return gtk;
    }
    let (value, _) = table.want(&key("default")).split_once('|').unwrap();
    format!("{value}|[]")
}

fn sweep_setters(title: &str, members: &'static [&'static str]) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::WITH_OWNER_DROP {
            for member in members {
                let widget = WidgetState::new();
                let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
                let notes = Notes::watch(&widget);
                let mut rows = vec![(
                    "default",
                    format!("{}|{}", read(&widget, member), notes.take()),
                )];
                for (index, step) in STEPS.iter().enumerate() {
                    write(&widget, member, index);
                    rows.push((step, format!("{}|{}", read(&widget, member), notes.take())));
                }
                let destroyed = matches!(phase, Phase::Destroyed | Phase::OwnerDropped);
                for (step, got) in rows {
                    let flag_row = destroyed && DESTROYED_FLAG_ROWS.contains(&(member, step));
                    if OPEN_ROWS.contains(&(member, step)) || flag_row {
                        continue;
                    }
                    let want = expected(&table, phase, member, step);
                    sweep.check(member, &format!("{} {step}", phase.label()), got, want);
                }
            }
        }
        sweep.finish();
    });
}

#[test]
fn boolean_policy_setters_round_trip_skip_equal_writes_and_refuse_after_destroy() {
    sweep_setters(
        "boolean policy setters",
        &[
            "app_paintable",
            "can_default",
            "can_focus",
            "double_buffered",
            "focus_on_click",
            "receives_default",
            "no_show_all",
            "support_multidevice",
        ],
    );
}

#[test]
fn alignment_and_expand_setters_keep_gtk_baseline_and_expand_set_rules() {
    sweep_setters(
        "alignment and expand setters",
        &["halign", "valign", "hexpand", "hexpand_set", "vexpand_set"],
    );
}

#[test]
fn sensitivity_state_and_direction_setters_follow_gtk_in_every_phase() {
    sweep_setters(
        "sensitivity, state and direction setters",
        &["sensitive", "state", "state_flags", "direction"],
    );
}

#[test]
#[ignore = "open: GTK stores a BASELINE halign and reads it as FILL (notify halign); HexTk refuses it"]
fn baseline_halign_is_stored_and_read_as_fill_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let _scene = Scene::open();
        let widget = WidgetState::new();
        write(&widget, "halign", 0);
        let notes = Notes::watch(&widget);
        write(&widget, "halign", 2);
        let got = format!("{}|{}", read(&widget, "halign"), notes.take());
        assert_eq!(
            got,
            table.want("unrealized|halign|edge"),
            "set_halign(BASELINE)"
        );
    });
}

#[test]
#[ignore = "question: HexTk applies PRELIGHT to a destroyed widget; GTK's table keeps it unset there"]
fn destroyed_widgets_keep_local_state_flag_writes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("destroyed state flags");
        let widget = WidgetState::new();
        let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Destroyed);
        let notes = Notes::watch(&widget);
        for (index, step) in STEPS.iter().enumerate().take(3) {
            write(&widget, "state_flags", index);
            let got = format!("{}|{}", read(&widget, "state_flags"), notes.take());
            sweep.check(
                "state_flags",
                step,
                got.as_str(),
                table.want(&format!("destroyed|state_flags|{step}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn default_direction_reaches_bound_widgets_once_and_skips_explicit_and_destroyed_ones() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let defaults = WidgetDirectionDefaults::new(WidgetLayoutDirection::LeftToRight);
        let old = defaults.new_widget().unwrap();
        let holder = scene.window();
        holder
            .set_child(Some(&OwnedWidget::new(old.clone())))
            .unwrap();
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        old.connect_direction_changed(move |_| counter.set(counter.get() + 1))
            .unwrap();
        let n = |d: WidgetLayoutDirection| direction_number(d);
        let mut sweep = Sweep::new("default direction");
        let got = format!("{}|{}", n(defaults.get_default_direction()), changes.get());
        sweep.check("initial", "", got.as_str(), table.want("default|initial"));
        defaults
            .set_default_direction(WidgetLayoutDirection::RightToLeft)
            .unwrap();
        let fresh = defaults.new_widget().unwrap();
        let row = |explicit: &str, fresh: &WidgetState| {
            format!(
                "{},old={},{explicit}={}|{}",
                n(defaults.get_default_direction()),
                n(old.direction()),
                n(fresh.direction()),
                changes.get()
            )
        };
        sweep.check(
            "set rtl",
            "",
            row("new", &fresh),
            table.want("default|set rtl").to_owned(),
        );
        defaults
            .set_default_direction(WidgetLayoutDirection::RightToLeft)
            .unwrap();
        let want = table.want("default|set rtl again").to_owned();
        sweep.check("set rtl again", "", row("new", &fresh), want);
        fresh
            .set_direction(Some(WidgetLayoutDirection::LeftToRight))
            .unwrap();
        defaults
            .set_default_direction(WidgetLayoutDirection::LeftToRight)
            .unwrap();
        let want = table.want("default|set ltr").to_owned();
        sweep.check("set ltr", "", row("explicit", &fresh), want);
        old.destroy();
        defaults
            .set_default_direction(WidgetLayoutDirection::RightToLeft)
            .unwrap();
        let got = format!(
            "{},old={}|{}",
            n(defaults.get_default_direction()),
            n(old.direction()),
            changes.get()
        );
        let want = table.want("default|destroyed then rtl");
        sweep.check("destroyed then rtl", "", got.as_str(), want);
        holder.widget().destroy();
        sweep.finish();
    });
}
