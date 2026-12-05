//! Module: hex_toolkit.tests.verify_gtk.r07.cfbutton
//! Purpose: Check GtkColorButton and GtkFontButton against GTK 3.24: color-set and font-set
//! with their class handlers through the buttons' own dialogs (OK with a new or the same value,
//! OK twice, Cancel, the delete response), re-entrant handlers (setting the value, disconnecting
//! themselves, destroying the button), the button destroyed while its dialog is open, setters
//! and getters at their limits, and constructors and property writes in every phase.
//! Created: 2026-11-28
//! Architecture: probes/cfbutton.out (V/probes/gtk2-r07/cfbutton.c, C subclasses logging their
//! class handlers). Rust class objects log "vf:..."; dialogs open on the runner's Xvfb over a
//! mapped scene window and are answered with response(). Fixture fonts only.

use crate::fixture::{fixture_font_map, on_scenario_stack};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::color_chooser::{ColorButton, ColorButtonClass, ColorControlValue};
use hex_toolkit::dialog::ResponseId;
use hex_toolkit::font_chooser::{FontButton, FontButtonClass, FontChooserError};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/cfbutton.out");
const KEY_FIELDS: usize = 2;
const NAMES: [&str; 13] = [
    "rgba",
    "color",
    "alpha",
    "use-alpha",
    "title",
    "show-editor",
    "font-name",
    "font",
    "font-desc",
    "show-size",
    "show-style",
    "use-font",
    "use-size",
];
const RED: GdkRgba = GdkRgba {
    red: 1.0,
    green: 0.0,
    blue: 0.0,
    alpha: 1.0,
};
const BLUE: GdkRgba = GdkRgba {
    red: 0.0,
    green: 0.0,
    blue: 1.0,
    alpha: 1.0,
};
const GREEN: GdkRgba = GdkRgba {
    red: 0.0,
    green: 1.0,
    blue: 0.0,
    alpha: 1.0,
};
const GREY: GdkRgba = GdkRgba {
    red: 0.5,
    green: 0.5,
    blue: 0.5,
    alpha: 1.0,
};

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: impl Into<String>) {
        self.0.borrow_mut().push(entry.into());
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

struct ColorRecorder(Log);

impl ColorButtonClass for ColorRecorder {
    fn color_set(&self, _button: &ColorButton) {
        self.0.push("vf:color-set");
    }
}

struct FontRecorder(Log);

impl FontButtonClass for FontRecorder {
    fn font_set(&self, _button: &FontButton) -> Result<(), FontChooserError> {
        self.0.push("vf:font-set");
        Ok(())
    }
}

/// Logs the probe's named notifies as "n:name"; with bare names when the probe prints them so.
fn watch(widget: &WidgetState, log: &Log, prefixed: bool) {
    let sink = log.clone();
    let _ = widget.connect_notify(None, move |event| {
        if NAMES.contains(&event.name) {
            if prefixed {
                sink.push(format!("n:{}", event.name));
            } else {
                sink.push(event.name);
            }
        }
    });
}

/// ColorButton notifies through its change signal (one entry per notified property).
fn color_watch(b: &ColorButton, log: &Log, prefixed: bool) {
    let sink = log.clone();
    b.connect_changed(move |change| {
        if prefixed {
            sink.push(format!("n:{}", change.property));
        } else {
            sink.push(change.property.to_string());
        }
    });
}

fn color_state(b: &ColorButton) -> String {
    let c = b.get_rgba();
    let col = b.get_color();
    format!(
        "{:.3},{:.3},{:.3},{:.3} {},{},{} {} {} {}",
        c.red,
        c.green,
        c.blue,
        c.alpha,
        col.red,
        col.green,
        col.blue,
        b.get_alpha(),
        u8::from(b.get_use_alpha()),
        b.get_title().unwrap_or_else(|| "null".to_owned())
    )
}

fn font_state(b: &FontButton) -> String {
    format!(
        "{} {} {} {} {} {}",
        b.font_name(),
        u8::from(b.show_size()),
        u8::from(b.show_style()),
        u8::from(b.use_font()),
        u8::from(b.use_size()),
        b.title().unwrap_or_else(|| "null".to_owned())
    )
}

fn color_case(scene: &Scene, mode: &str) -> String {
    let log = Log::default();
    let b = ColorButton::with_class(RED, Rc::new(ColorRecorder(log.clone()))).unwrap();
    let _placed = scene.place(&OwnedWidget::new(b.clone()), Phase::Mapped);
    color_watch(&b, &log, true);
    let own: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
    let (sink, handle, weak_id, mode_owned) =
        (log.clone(), b.clone(), own.clone(), mode.to_owned());
    let first = b.connect_color_set(move |_| {
        sink.push("color-set");
        match mode_owned.as_str() {
            "handler sets rgba" => {
                let _ = handle.set_rgba(GREY);
            }
            "handler disconnects itself" => {
                if let Some(id) = weak_id.get() {
                    handle.disconnect(id);
                }
            }
            "handler destroys button" => handle.widget().destroy(),
            _ => {}
        }
    });
    own.set(Some(first));
    let sink = log.clone();
    let _ = b.connect_color_set(move |_| sink.push("color-set-late"));
    log.take();
    let rounds = if mode == "ok twice" { 2 } else { 1 };
    for round in 0..rounds {
        b.button().clicked().unwrap();
        let dialog = b.editor_window().expect("clicking opens the color dialog");
        let pick = match (mode, round) {
            (_, 1) => GREEN,
            ("ok same", _) => RED,
            ("ok alpha without use-alpha", _) => GdkRgba {
                red: 0.0,
                green: 1.0,
                blue: 0.0,
                alpha: 0.5,
            },
            _ => BLUE,
        };
        dialog.set_rgba(pick).unwrap();
        let response = match mode {
            "cancel" => ResponseId::CANCEL,
            "delete response" => ResponseId::DELETE_EVENT,
            _ => ResponseId::OK,
        };
        if mode == "button destroyed while open" {
            b.widget().destroy();
            let open = !dialog.window().widget().is_destroyed();
            log.push(format!("dialog={}", u8::from(open)));
            if open {
                let _ = dialog.dialog().response(ResponseId::OK);
            }
            return format!("{}|{}", log.take(), color_state(&b));
        }
        dialog.dialog().response(response).unwrap();
        scene.settle_for(std::time::Duration::from_millis(20));
        log.push(format!(
            "visible={}",
            u8::from(dialog.window().widget().is_visible())
        ));
    }
    let got = format!("{}|{}", log.take(), color_state(&b));
    if let Some(dialog) = b.editor_window() {
        dialog.window().widget().destroy();
    }
    got
}

fn font_case(scene: &Scene, mode: &str) -> String {
    let log = Log::default();
    let b = FontButton::with_class(fixture_font_map(), Rc::new(FontRecorder(log.clone()))).unwrap();
    b.set_font_name("Sans 12").unwrap();
    let _placed = scene.place(&OwnedWidget::new(b.clone()), Phase::Mapped);
    watch(&b.widget(), &log, true);
    let own: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
    let (sink, handle, weak_id, mode_owned) =
        (log.clone(), b.clone(), own.clone(), mode.to_owned());
    let first = b.connect_font_set(move |_| {
        sink.push("font-set");
        match mode_owned.as_str() {
            "handler sets font" => {
                let _ = handle.set_font_name("Sans 9");
            }
            "handler disconnects itself" => {
                if let Some(id) = weak_id.get() {
                    handle.disconnect_font_set(id);
                }
            }
            "handler destroys button" => handle.widget().destroy(),
            _ => {}
        }
    });
    own.set(Some(first));
    let sink = log.clone();
    let _ = b.connect_font_set(move |_| sink.push("font-set-late"));
    log.take();
    let rounds = if mode == "ok twice" { 2 } else { 1 };
    for _ in 0..rounds {
        b.button().clicked().unwrap();
        let dialog = b.open_dialog().expect("the font dialog is open");
        let response = match mode {
            "cancel" => ResponseId::CANCEL,
            "delete response" => ResponseId::DELETE_EVENT,
            _ => ResponseId::OK,
        };
        if mode == "button destroyed while open" {
            b.widget().destroy();
            let open = !dialog.window().widget().is_destroyed();
            log.push(format!("dialog={}", u8::from(open)));
            if open {
                let _ = dialog.dialog().response(ResponseId::OK);
            }
            return format!("{}|{}", log.take(), font_state(&b));
        }
        dialog.dialog().response(response).unwrap();
        scene.settle_for(std::time::Duration::from_millis(20));
        log.push(format!(
            "visible={}",
            u8::from(dialog.window().widget().is_visible())
        ));
        if mode != "ok twice" {
            dialog.window().widget().destroy();
        }
    }
    format!("{}|{}", log.take(), font_state(&b))
}

/// Terminal destroy: the font dialog goes with its button, so no response reaches it; GTK keeps
/// it until finalize and runs font-set's class handler on the disposed button (then criticals).
const FONT_DESTROYED_OPEN: (&str, &str) = (
    "[dialog=1,vf:font-set]|Sans 12 1 1 0 0 Pick a Font",
    "[dialog=0]|Sans 12 1 1 0 0 Pick a Font",
);

/// Terminal destroy: a destroyed color button refuses its retained dialog's color; GTK runs
/// color-set's class handler on the disposed button and stores the color (then criticals).
const COLOR_DESTROYED_OPEN: (&str, &str) = (
    "[dialog=1,vf:color-set]|0.000,0.000,1.000,1.000 0,0,65535 65535 0 Pick a Color",
    "[dialog=1]|1.000,0.000,0.000,1.000 65535,0,0 65535 0 Pick a Color",
);

const COLOR_MODES: [&str; 10] = [
    "ok",
    "ok same",
    "ok alpha without use-alpha",
    "ok twice",
    "cancel",
    "delete response",
    "handler sets rgba",
    "handler disconnects itself",
    "handler destroys button",
    "button destroyed while open",
];
const FONT_MODES: [&str; 8] = [
    "ok",
    "ok twice",
    "cancel",
    "delete response",
    "handler sets font",
    "handler disconnects itself",
    "handler destroys button",
    "button destroyed while open",
];

#[test]
fn color_and_font_set_dispatch_their_class_handlers_through_the_dialogs_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("color-set and font-set");
        for mode in COLOR_MODES {
            let got = color_case(&scene, mode);
            let mut want = table.want(&format!("color|{mode}"));
            if mode == "button destroyed while open" {
                assert_eq!(want, COLOR_DESTROYED_OPEN.0, "GTK's row as recorded");
                want = COLOR_DESTROYED_OPEN.1;
            }
            sweep.check(mode, "color", got.as_str(), want);
        }
        for mode in FONT_MODES {
            let got = font_case(&scene, mode);
            let mut want = table.want(&format!("font|{mode}"));
            if mode == "button destroyed while open" {
                assert_eq!(want, FONT_DESTROYED_OPEN.0, "GTK's row as recorded");
                want = FONT_DESTROYED_OPEN.1;
            }
            sweep.check(mode, "font", got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn color_and_font_button_setters_take_their_limits_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("color and font button setters at their limits");
        let mut row = |key: String, got: String| {
            sweep.check(&key, "limit", got.as_str(), table.want(&key));
        };
        let rgbas = [
            (
                "over one",
                GdkRgba {
                    red: 1.5,
                    green: -0.5,
                    blue: 0.25,
                    alpha: 2.0,
                },
            ),
            (
                "zero alpha",
                GdkRgba {
                    red: 0.0,
                    green: 0.0,
                    blue: 0.0,
                    alpha: 0.0,
                },
            ),
            (
                "tiny",
                GdkRgba {
                    red: 1e-9,
                    green: 0.999999,
                    blue: 0.5,
                    alpha: 0.0001,
                },
            ),
        ];
        for (name, rgba) in rgbas {
            let b = ColorButton::new().unwrap();
            let log = Log::default();
            color_watch(&b, &log, false);
            let _ = b.set_rgba(rgba);
            row(
                format!("climit|set_rgba {name}"),
                format!("{}|{}", color_state(&b), log.take()),
            );
        }
        for alpha in [0u16, 1, 32767, 32768, 65534, 65535] {
            let b = ColorButton::new().unwrap();
            let log = Log::default();
            color_watch(&b, &log, true);
            let _ = b.set_alpha(alpha);
            let _ = b.set_alpha(alpha);
            row(
                format!("climit|set_alpha {alpha}"),
                format!("{}|{}", color_state(&b), log.take()),
            );
        }
        let colors = [(0u16, 0u16, 0u16), (65535, 65535, 65535), (1, 32768, 65534)];
        for (index, (red, green, blue)) in colors.into_iter().enumerate() {
            let b = ColorButton::new().unwrap();
            let log = Log::default();
            color_watch(&b, &log, true);
            let color = GdkColor {
                pixel: 0,
                red,
                green,
                blue,
            };
            let _ = b.set_color(color);
            let _ = b.set_color(color);
            row(
                format!("climit|set_color {index}"),
                format!("{}|{}", color_state(&b), log.take()),
            );
        }
        let b = ColorButton::new().unwrap();
        let log = Log::default();
        color_watch(&b, &log, true);
        for (index, value) in [true, true, false, false].into_iter().enumerate() {
            let _ = b.set_use_alpha(value);
            let key = format!("climit|set_use_alpha {index} {}", u8::from(value));
            row(key, format!("{}|{}", color_state(&b), log.take()));
        }
        let titles = [Some("T"), Some("T"), Some(""), None, None];
        for (index, title) in titles.into_iter().enumerate() {
            let _ = b.set_title(title);
            row(
                format!("climit|set_title {index}"),
                format!("{}|{}", color_state(&b), log.take()),
            );
        }
        let f = FontButton::new_with_font(fixture_font_map(), "Sans 12").unwrap();
        let log = Log::default();
        watch(&f.widget(), &log, true);
        type Setter = fn(&FontButton, bool) -> Result<(), FontChooserError>;
        let setters: [(&str, Setter); 4] = [
            ("set_show_size", FontButton::set_show_size),
            ("set_show_style", FontButton::set_show_style),
            ("set_use_font", FontButton::set_use_font),
            ("set_use_size", FontButton::set_use_size),
        ];
        for (name, set) in setters {
            for (index, value) in [true, true, false, false].into_iter().enumerate() {
                let _ = set(&f, value);
                let key = format!("flimit|{name} {index} {}", u8::from(value));
                row(key, format!("{}|{}", font_state(&f), log.take()));
            }
        }
        for (index, title) in titles.into_iter().enumerate() {
            let _ = f.set_title(title);
            row(
                format!("flimit|set_title {index}"),
                format!("{}|{}", font_state(&f), log.take()),
            );
        }
        sweep.finish();
    });
}

/// Terminal destroy: a destroyed color button refuses property writes and keeps its colour
/// (GTK's disposed button takes them and notifies).
fn destroyed_prop_row(start: &str) -> String {
    format!("{start} []|{start} []|0 []")
}

#[test]
fn color_and_font_buttons_construct_and_take_property_writes_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("color and font button constructors and properties");
        for phase in Phase::ALL {
            let color = GdkColor {
                pixel: 0,
                red: 1000,
                green: 2000,
                blue: 3000,
            };
            let subjects = [
                ("color new", Some(ColorButton::new().unwrap()), None),
                (
                    "color new_with_color",
                    Some(ColorButton::new_with_color(color).unwrap()),
                    None,
                ),
                (
                    "font new_with_font",
                    None,
                    Some(FontButton::new_with_font(fixture_font_map(), "Monospace 10").unwrap()),
                ),
            ];
            for (name, color_button, font_button) in subjects {
                let label = format!("{name} {}", phase.label());
                if let Some(b) = color_button {
                    let _placed = scene.place(&OwnedWidget::new(b.clone()), phase);
                    let start = color_state(&b);
                    sweep.check(
                        &label,
                        "ctor",
                        start.as_str(),
                        table.want(&format!("ctor|{label}")),
                    );
                    let log = Log::default();
                    color_watch(&b, &log, true);
                    let _ = b.set_property("rgba", ColorControlValue::Rgba(GREEN));
                    let after_rgba = format!("{} {}", color_state(&b), log.take());
                    let blue = GdkColor {
                        pixel: 0,
                        red: 0,
                        green: 0,
                        blue: 65535,
                    };
                    let _ = b.set_property("color", ColorControlValue::Color(blue));
                    let after_color = format!("{} {}", color_state(&b), log.take());
                    let _ = b.set_property("show-editor", ColorControlValue::Bool(true));
                    let shown = match b.get_property("show-editor") {
                        Ok(ColorControlValue::Bool(value)) => u8::from(value),
                        _ => 0,
                    };
                    let got = format!("{after_rgba}|{after_color}|{shown} {}", log.take());
                    let want = if phase == Phase::Destroyed {
                        destroyed_prop_row(&start)
                    } else {
                        table.want(&format!("prop|{label}")).to_owned()
                    };
                    sweep.check(&label, "prop", got, want);
                }
                if let Some(f) = font_button {
                    let _placed = scene.place(&OwnedWidget::new(f.clone()), phase);
                    let got = font_state(&f);
                    sweep.check(
                        &label,
                        "ctor",
                        got.as_str(),
                        table.want(&format!("ctor|{label}")),
                    );
                }
            }
        }
        sweep.finish();
    });
}
