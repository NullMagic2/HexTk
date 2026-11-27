//! Module: hex_toolkit.tests.verify_gtk.k11.colors
//! Purpose: Sweep GtkColorSelection (current and previous colors, alpha, opacity and palette
//! flags, notifies and color-changed in every phase), its palette strings and screen hook, and
//! GtkHSV (color, metrics, guarded inputs, move and changed, conversions).
//! Created: 2026-11-23
//! Architecture: Rows come from probes/colors.out (V/probes/gtk-k11/colors.c). Each ColorSelection
//! row places a fresh selection, runs one member and prints the colors, the notifies and the
//! color-changed count. GTK's disposed selection still stores colors; terminal destroy refuses.

use crate::fixture::on_scenario_stack;
use crate::gtk_k11_support::{KEY_FIELDS, Stage};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::HsvColor;
use hex_toolkit::color::GdkRgba;
use hex_toolkit::color_chooser::{
    ColorControlValue, ColorPaletteHooks, ColorPaletteWithScreenHook, ColorSelection, Hsv,
    HsvMetrics,
};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::widget::WidgetFocusDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/colors.out");
const MEMBERS: [&str; 15] = [
    "defaults",
    "set_current_rgba",
    "set_current_rgba opacity",
    "set_current_rgba twice",
    "set_current_rgba same",
    "set_current_rgba out of range",
    "set_current_color",
    "set_current_alpha",
    "set_previous_rgba",
    "set_previous_color",
    "set_previous_alpha",
    "set_has_opacity_control",
    "set_has_palette",
    "prop current-rgba",
    "prop current-alpha",
];
const DEFAULT_STATE: &str = "cur=1.000,1.000,1.000,1.000 prev=1.000,1.000,1.000,1.000 \
     curc=65535,65535,65535 prevc=65535,65535,65535 ca=65535 pa=65535 op=true pal=false adj=false";

/// Terminal destroy: a destroyed selection refuses every write, keeps the default colors and
/// emits nothing (GTK's disposed selection still stores the colors and notifies).
fn destroyed_row(member: &str) -> Option<String> {
    let flags = match member {
        "defaults" => return None,
        "set_has_opacity_control" | "set_has_palette" => "[] [] changed=0",
        _ => "[] changed=0",
    };
    Some(format!("{DEFAULT_STATE} {flags}"))
}

fn rgba(color: GdkRgba) -> String {
    format!(
        "{:.3},{:.3},{:.3},{:.3}",
        color.red, color.green, color.blue, color.alpha
    )
}

fn col(color: GdkColor) -> String {
    format!("{},{},{}", color.red, color.green, color.blue)
}

fn gdk_color(red: u16, green: u16, blue: u16) -> GdkColor {
    GdkColor {
        pixel: 0,
        red,
        green,
        blue,
    }
}

fn state(s: &ColorSelection) -> String {
    format!(
        "cur={} prev={} curc={} prevc={} ca={} pa={} op={} pal={} adj={}",
        rgba(s.get_current_rgba()),
        rgba(s.get_previous_rgba()),
        col(s.get_current_color()),
        col(s.get_previous_color()),
        s.get_current_alpha(),
        s.get_previous_alpha(),
        s.get_has_opacity_control(),
        s.get_has_palette(),
        s.is_adjusting()
    )
}

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<&'static str>>>);

impl Log {
    fn take(&self) -> String {
        let names: Vec<&str> = self.0.borrow_mut().drain(..).collect();
        format!("[{}]", names.join(","))
    }
}

fn member(s: &ColorSelection, name: &str, log: &Log, changed: &Cell<usize>) -> String {
    let c = GdkRgba::new(0.2, 0.4, 0.6, 0.5);
    let wild = GdkRgba::new(1.5, -0.5, 0.25, 2.0);
    let gc = gdk_color(0x1000, 0x8000, 0xffff);
    changed.set(0);
    let reset = |log: &Log| {
        log.take();
        changed.set(0);
    };
    match name {
        "defaults" => return state(s),
        "set_current_rgba" => drop(s.set_current_rgba(c)),
        "set_current_rgba opacity" => {
            let _ = s.set_has_opacity_control(true);
            log.take();
            let _ = s.set_current_rgba(c);
        }
        "set_current_rgba twice" => {
            let _ = s.set_current_rgba(c);
            reset(log);
            let _ = s.set_current_rgba(GdkRgba::new(0.9, 0.1, 0.1, 1.0));
        }
        "set_current_rgba same" => {
            let _ = s.set_current_rgba(c);
            reset(log);
            let _ = s.set_current_rgba(c);
        }
        "set_current_rgba out of range" => {
            let _ = s.set_has_opacity_control(true);
            log.take();
            let _ = s.set_current_rgba(wild);
        }
        "set_current_color" => drop(s.set_current_color(gc)),
        "set_current_alpha" => {
            let _ = s.set_has_opacity_control(true);
            log.take();
            let _ = s.set_current_alpha(0x8000);
        }
        "set_previous_rgba" => drop(s.set_previous_rgba(c)),
        "set_previous_color" => drop(s.set_previous_color(gc)),
        "set_previous_alpha" => {
            let _ = s.set_has_opacity_control(true);
            log.take();
            let _ = s.set_previous_alpha(0x4000);
        }
        "set_has_opacity_control" | "set_has_palette" => {
            let set = |value| {
                if name == "set_has_palette" {
                    s.set_has_palette(value)
                } else {
                    s.set_has_opacity_control(value)
                }
            };
            let _ = set(true);
            let first = log.take();
            let _ = set(true);
            return format!(
                "{} {first} {} changed={}",
                state(s),
                log.take(),
                changed.get()
            );
        }
        "prop current-rgba" => drop(s.set_property("current-rgba", ColorControlValue::Rgba(c))),
        "prop current-alpha" => {
            drop(s.set_property("current-alpha", ColorControlValue::Alpha(0x2000)))
        }
        _ => unreachable!("unknown member {name}"),
    }
    format!("{} {} changed={}", state(s), log.take(), changed.get())
}

fn selection_rows(filter: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let stage = Stage::new(&scene);
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in MEMBERS.iter().copied().filter(|name| filter(name)) {
                let selection = ColorSelection::new().unwrap();
                let changed = Rc::new(Cell::new(0));
                let sink = changed.clone();
                selection.connect_color_changed(move |_| sink.set(sink.get() + 1));
                let placed = stage.place(&OwnedWidget::new(selection.clone()), phase);
                let log = Log::default();
                let sink = log.clone();
                selection.connect_property_changed(move |change| {
                    sink.0.borrow_mut().push(change.property)
                });
                let got = member(&selection, name, &log, &changed);
                drop(placed);
                let gtk = table
                    .want(&format!("cs-{}|{name}", phase.label()))
                    .to_owned();
                let want = match phase {
                    Phase::Destroyed => destroyed_row(name).unwrap_or(gtk),
                    _ => gtk,
                };
                sweep.check(&format!("ColorSelection::{name}"), phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn color_selection_current_color_setters_notify_and_emit_like_gtk_in_every_phase() {
    selection_rows(
        |name| name.starts_with("set_current") || name == "defaults",
        "ColorSelection current colors",
    );
}

#[test]
fn color_selection_previous_flags_and_property_writes_match_gtk_in_every_phase() {
    selection_rows(
        |name| !name.starts_with("set_current") && name != "defaults",
        "ColorSelection previous colors and flags",
    );
}

#[test]
fn color_selection_palette_strings_and_screen_hook_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("ColorSelection palette strings");
    let palettes = [
        "#FF0000:#00ff00",
        "red:blue",
        "#FF0000",
        "",
        "zz",
        "#FF0000:zz",
        "#123:#112233",
    ];
    for text in palettes {
        let got = match ColorSelection::palette_from_string(text) {
            Ok(colors) => {
                let list: Vec<String> = colors.iter().map(|color| col(*color)).collect();
                format!("1 n={} {}", colors.len(), list.join(";"))
            }
            Err(_) => "0 n=-1 ".to_owned(),
        };
        let key = format!("palette|from_string [{text}]");
        sweep.check(
            "palette_from_string",
            text,
            got,
            table.want(&key).to_owned(),
        );
        if let Ok(colors) = ColorSelection::palette_from_string(text) {
            let key = format!("palette|to_string [{text}]");
            let got = ColorSelection::palette_to_string(&colors);
            sweep.check("palette_to_string", text, got, table.want(&key).to_owned());
        }
    }
    let odd = [gdk_color(0x1234, 0xabcd, 0xff00)];
    let got = ColorSelection::palette_to_string(&odd);
    sweep.check(
        "palette_to_string",
        "odd",
        got,
        table.want("palette|to_string odd").to_owned(),
    );
    let got = format!("[{}]", ColorSelection::palette_to_string(&[]));
    sweep.check(
        "palette_to_string",
        "empty",
        got,
        table.want("palette|to_string empty").to_owned(),
    );
    let registry = hex_toolkit::settings::SettingsRegistry::default();
    let hooks = ColorPaletteHooks::new(&registry);
    let ours: ColorPaletteWithScreenHook = Rc::new(|_, _| Ok(()));
    let first = hooks.set_change_palette_with_screen_hook(Some(ours.clone()));
    let second = hooks.set_change_palette_with_screen_hook(first.clone());
    let got = format!(
        "first={} second={}",
        // No hook is HexTk's form of GTK's default hook (save_palette writes gtk-color-palette).
        if first.is_none() { "default" } else { "other" },
        if second.as_ref().is_some_and(|hook| Rc::ptr_eq(hook, &ours)) {
            "ours"
        } else {
            "other"
        }
    );
    sweep.check(
        "set_change_palette_with_screen_hook",
        "swap",
        got,
        table.want("palette|hook").to_owned(),
    );
    sweep.finish();
}

fn hsv_state(hsv: &Hsv) -> String {
    let color = hsv.get_color();
    let metrics = hsv.get_metrics();
    format!(
        "h={:.3} s={:.3} v={:.3} size={} ring={} adj={}",
        color.hue,
        color.saturation,
        color.value,
        metrics.size,
        metrics.ring_width,
        hsv.is_adjusting()
    )
}

fn hsv_color(hue: f64, saturation: f64, value: f64) -> HsvColor {
    HsvColor {
        hue,
        saturation,
        value,
    }
}

#[test]
fn hsv_color_metrics_guards_and_moves_match_gtk_in_live_phases() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("HSV");
        for phase in [Phase::Unrealized, Phase::Mapped, Phase::Hidden] {
            let hsv = Hsv::new().unwrap();
            let changed = Rc::new(Cell::new(0));
            let sink = changed.clone();
            hsv.connect_changed(move |_| sink.set(sink.get() + 1));
            // A fresh toplevel per phase: GTK's window map moves the initial focus into the
            // selector (onto its ring), which the moves below depend on.
            let placed = scene.place(&OwnedWidget::new(hsv.clone()), phase);
            let mut row = |case: &str, got: String| {
                let want = table
                    .want(&format!("hsv-{}|{case}", phase.label()))
                    .to_owned();
                sweep.check(&format!("HSV::{case}"), phase.label(), got, want);
            };
            row("defaults", hsv_state(&hsv));
            let colors = [
                ("set_color", hsv_color(0.25, 0.5, 0.75)),
                ("set_color same", hsv_color(0.25, 0.5, 0.75)),
                ("set_color hue 1.5", hsv_color(1.5, 0.5, 0.75)),
                ("set_color sat -0.1", hsv_color(0.5, -0.1, 0.75)),
                ("set_color edge", hsv_color(1.0, 1.0, 0.0)),
            ];
            for (case, color) in colors {
                changed.set(0);
                let _ = hsv.set_color(color);
                row(
                    case,
                    format!("{} changed={}", hsv_state(&hsv), changed.get()),
                );
            }
            changed.set(0);
            let metrics = |size, ring_width| HsvMetrics { size, ring_width };
            let _ = hsv.set_metrics(metrics(120, 15));
            row(
                "set_metrics",
                format!("{} changed={}", hsv_state(&hsv), changed.get()),
            );
            for (case, size, ring) in [
                ("size 0", 0, 15),
                ("ring 0", 50, 0),
                ("ring over half", 50, 30),
            ] {
                let _ = hsv.set_metrics(metrics(size, ring));
                row(&format!("set_metrics {case}"), hsv_state(&hsv));
            }
            let _ = hsv.set_color(hsv_color(0.25, 0.5, 0.75));
            let moves = Rc::new(Cell::new(0));
            let sink = moves.clone();
            let id = hsv.connect_move(move |_| sink.set(sink.get() + 1));
            changed.set(0);
            let _ = hsv.move_color(WidgetFocusDirection::Up);
            row(
                "move up",
                format!(
                    "{} moves={} changed={}",
                    hsv_state(&hsv),
                    moves.get(),
                    changed.get()
                ),
            );
            for (case, direction) in [
                ("move left", WidgetFocusDirection::Left),
                ("move down", WidgetFocusDirection::Down),
                ("move right", WidgetFocusDirection::Right),
            ] {
                changed.set(0);
                let _ = hsv.move_color(direction);
                row(
                    case,
                    format!("{} changed={}", hsv_state(&hsv), changed.get()),
                );
            }
            hsv.disconnect(id);
            drop(placed);
        }
        sweep.finish();
    });
}

#[test]
fn hsv_to_rgb_and_back_matches_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("HSV conversions");
    let cases = [
        (0.0, 0.0, 0.0),
        (0.0, 1.0, 1.0),
        (1.0 / 3.0, 1.0, 1.0),
        (0.5, 0.5, 0.5),
        (0.9, 0.25, 0.8),
        (1.0, 1.0, 1.0),
    ];
    for (h, s, v) in cases {
        let [r, g, b] = hex_toolkit::hsv_to_rgb(hsv_color(h, s, v)).unwrap();
        let back = hex_toolkit::rgb_to_hsv(r, g, b).unwrap();
        let got = format!(
            "{r:.3},{g:.3},{b:.3} back={:.3},{:.3},{:.3}",
            back.hue, back.saturation, back.value
        );
        let key = format!("hsv|to_rgb {h:.3},{s:.3},{v:.3}");
        sweep.check("hsv_to_rgb", &key, got, table.want(&key).to_owned());
    }
    sweep.finish();
}

#[test]
fn hsv_and_color_selection_signals_run_retire_and_stop_at_destroy_like_gtk() {
    use crate::gtk_k08_support::{SignalCase, check_signal};
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("HSV and ColorSelection signals");
        let hue = Rc::new(Cell::new(0.1));
        let next_hue = move || {
            let value = if hue.get() > 0.5 {
                0.1
            } else {
                hue.get() + 0.1
            };
            hue.set(value);
            value
        };
        for name in ["hsv changed", "hsv move"] {
            let hsv = Hsv::new().unwrap();
            let placed = scene.place(&OwnedWidget::new(hsv.clone()), Phase::Mapped);
            let (connect_hsv, disconnect_hsv, trigger_hsv) =
                (hsv.clone(), hsv.clone(), hsv.clone());
            let next_hue = next_hue.clone();
            let moves = name == "hsv move";
            let case = SignalCase {
                widget: hsv.widget(),
                connect: Box::new(move |hook| {
                    Some(if moves {
                        connect_hsv.connect_move(move |_| hook())
                    } else {
                        connect_hsv.connect_changed(move |_| hook())
                    })
                }),
                disconnect: Rc::new(move |id| disconnect_hsv.disconnect(id)),
                trigger: Box::new(move || {
                    let _ = if moves {
                        trigger_hsv.move_color(WidgetFocusDirection::Up)
                    } else {
                        trigger_hsv.set_color(hsv_color(next_hue(), 0.5, 0.5))
                    };
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
            drop(placed);
        }
        let selection = ColorSelection::new().unwrap();
        let placed = scene.place(&OwnedWidget::new(selection.clone()), Phase::Mapped);
        let (connect, disconnect, trigger) =
            (selection.clone(), selection.clone(), selection.clone());
        let case = SignalCase {
            widget: selection.widget(),
            connect: Box::new(move |hook| Some(connect.connect_color_changed(move |_| hook()))),
            disconnect: Rc::new(move |id| disconnect.disconnect(id)),
            trigger: Box::new(move || {
                let _ = trigger.set_current_rgba(GdkRgba::new(next_hue(), 0.2, 0.3, 1.0));
            }),
        };
        check_signal(&mut sweep, &table, "colorsel color-changed", &case);
        drop(placed);
        sweep.finish();
    });
}
