//! Module: hex_toolkit.tests.verify_gtk.k08.misc
//! Purpose: Sweep GtkActionable (on GtkButton), GtkMisc and GtkArrow, GtkSeparator
//! (GtkOrientable), GtkColorButton, GtkFontButton and GtkModelButton members, properties,
//! guarded inputs and constructors in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/misc.out (V/probes/gtk-k08/misc.c). Each row runs on a
//! fresh widget placed in the phase and logs the notify names of its class's properties; the
//! color button's typed change channel is its notify twin. GTK crashes on some writes to a
//! destroyed color, font or model button, so the probe skips those rows ("skipped") and HexTk's
//! terminal destroy alone defines them: the write is refused and nothing notifies.

use crate::fixture::{fixture_font_map, on_scenario_stack};
use crate::gtk_k08_support::{KEY_FIELDS, Log, destroyed_or, refused};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::action::{Actionable, ActionableProperty, ActionablePropertyValue};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::GdkRgba;
use hex_toolkit::color_chooser::ColorButton;
use hex_toolkit::drawing_area::DrawingArea;
use hex_toolkit::font_chooser::FontButton;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::misc::{Arrow, ArrowType, MiscValue};
use hex_toolkit::model_button::{ModelButton, ModelButtonValue};
use hex_toolkit::separator::Separator;
use hex_toolkit::variant::VariantValue;
use hex_toolkit::widget::{Button, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/misc.out");
const ACTIONABLE: [&str; 2] = ["action-name", "action-target"];
const MISC: [&str; 6] = [
    "xalign",
    "yalign",
    "xpad",
    "ypad",
    "arrow-type",
    "shadow-type",
];
const ORIENTABLE: [&str; 1] = ["orientation"];
const FONT: [&str; 8] = [
    "font-name",
    "font",
    "font-desc",
    "show-size",
    "show-style",
    "use-font",
    "use-size",
    "title",
];
const MODEL: [&str; 9] = [
    "active",
    "centered",
    "icon",
    "iconic",
    "inverted",
    "menu-name",
    "text",
    "use-markup",
    "role",
];
/// Destroyed rows under terminal destroy (GTK's disposed widgets take the writes).
const DESTROYED_ROWS: [(&str, &str); 10] = [
    ("actionable|clear action name", "null null|[]"),
    ("actionable|set_action_name", "null null|[]"),
    ("actionable|set_action_target_value", "null null|[]"),
    ("actionable|set_action_target", "null null|[]"),
    ("actionable|set_action_target_value named", "null null|[]"),
    ("actionable|set_detailed_action_name", "null null|[]"),
    ("misc|set_alignment", "0.500 0.500 0 0 0 2|[]"),
    ("misc|set_padding", "0.500 0.500 0 0 0 2|[]"),
    ("misc|arrow set", "0.500 0.500 0 0 0 2|[]"),
    ("separator|set_orientation", "0|[]"),
];
/// The default state each skipped destroyed color or font row keeps.
const COLOR_DEFAULT: &str = "1.000,0.000,0.000,1.000 0 65535 Pick a Color|[]";
const FONT_DEFAULT: &str = "Sans 12 1 1 0 0 Pick a Font|[]";

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

#[derive(Clone)]
enum Subject {
    Actionable(Button),
    Misc(Arrow),
    Separator(Separator),
    Color(ColorButton),
    Font(FontButton),
    Model(ModelButton),
}

impl Subject {
    fn make(class: &str) -> Self {
        match class {
            "actionable" => Self::Actionable(Button::new("Go")),
            "misc" => Self::Misc(Arrow::new(ArrowType::Up, FrameShadowType::Out)),
            "separator" => Self::Separator(Separator::new(BoxOrientation::Horizontal)),
            "color" => Self::Color(
                ColorButton::new_with_rgba(GdkRgba {
                    red: 1.0,
                    green: 0.0,
                    blue: 0.0,
                    alpha: 1.0,
                })
                .unwrap(),
            ),
            "font" => Self::Font(FontButton::new_with_font(fixture_font_map(), "Sans 12").unwrap()),
            _ => Self::Model(ModelButton::new().unwrap()),
        }
    }

    fn widget(&self) -> WidgetState {
        match self {
            Self::Actionable(w) => w.widget().clone(),
            Self::Misc(w) => w.widget(),
            Self::Separator(w) => w.widget(),
            Self::Color(w) => w.widget(),
            Self::Font(w) => w.widget(),
            Self::Model(w) => w.widget(),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Self::Actionable(w) => OwnedWidget::new(w.clone()),
            Self::Misc(w) => OwnedWidget::new(w.clone()),
            Self::Separator(w) => OwnedWidget::new(w.clone()),
            Self::Color(w) => OwnedWidget::new(w.button()),
            Self::Font(w) => OwnedWidget::new(w.clone()),
            Self::Model(w) => OwnedWidget::new(w.button()),
        }
    }

    fn watch(&self, log: &Log) {
        if let Self::Color(color) = self {
            let sink = log.clone();
            color.connect_changed(move |change| sink.push(&format!("n:{}", change.property)));
            return;
        }
        let allowed: &'static [&'static str] = match self {
            Self::Actionable(_) => &ACTIONABLE,
            Self::Misc(_) => &MISC,
            Self::Separator(_) => &ORIENTABLE,
            Self::Font(_) => &FONT,
            _ => &MODEL,
        };
        let sink = log.clone();
        self.widget().connect_notify(None, move |event| {
            if allowed.contains(&event.name) {
                sink.push(&format!("n:{}", event.name));
            }
        });
    }
}

fn target_text(button: &Button) -> String {
    let target = button.get_action_target_value();
    match target
        .as_ref()
        .and_then(|t| t.downcast_ref::<VariantValue>())
    {
        Some(value) => value.to_canonical_text().unwrap_or_else(|_| "?".to_owned()),
        None if target.is_some() => "?".to_owned(),
        None => "null".to_owned(),
    }
}

fn action_state(button: &Button) -> String {
    let name = button
        .get_action_name()
        .unwrap_or_else(|| "null".to_owned());
    format!("{name} {}", target_text(button))
}

fn arrow_code(value: ArrowType) -> i32 {
    match value {
        ArrowType::Up => 0,
        ArrowType::Down => 1,
        ArrowType::Left => 2,
        ArrowType::Right => 3,
        ArrowType::None => 4,
    }
}

fn shadow_code(value: FrameShadowType) -> i32 {
    match value {
        FrameShadowType::None => 0,
        FrameShadowType::In => 1,
        FrameShadowType::Out => 2,
        FrameShadowType::EtchedIn => 3,
        FrameShadowType::EtchedOut => 4,
    }
}

fn misc_state(arrow: &Arrow) -> String {
    let (x, y) = arrow.misc().get_alignment();
    let (xp, yp) = arrow.misc().get_padding();
    format!(
        "{x:.3} {y:.3} {xp} {yp} {} {}",
        arrow_code(arrow.arrow_type()),
        shadow_code(arrow.shadow_type())
    )
}

fn orientation(value: BoxOrientation) -> i32 {
    i32::from(value == BoxOrientation::Vertical)
}

fn color_state(c: &ColorButton) -> String {
    let rgba = c.get_rgba();
    format!(
        "{:.3},{:.3},{:.3},{:.3} {} {} {}",
        rgba.red,
        rgba.green,
        rgba.blue,
        rgba.alpha,
        b01(c.get_use_alpha()),
        c.get_alpha(),
        c.get_title().unwrap_or_else(|| "null".to_owned())
    )
}

fn font_state(f: &FontButton) -> String {
    format!(
        "{} {} {} {} {} {}",
        f.font_name(),
        b01(f.show_size()),
        b01(f.show_style()),
        b01(f.use_font()),
        b01(f.use_size()),
        f.title().unwrap_or_else(|| "null".to_owned())
    )
}

fn int32(value: i32) -> Option<Rc<dyn std::any::Any>> {
    Some(Rc::new(VariantValue::Int32(value)))
}

type Member = fn(&Subject, &Log) -> String;

fn members() -> Vec<(&'static str, &'static str, Member)> {
    vec![
        ("actionable", "set_action_name", |s, _| {
            let Subject::Actionable(b) = s else {
                unreachable!()
            };
            let _ = b.set_action_name(Some("app.x"));
            let _ = b.set_action_name(Some("app.x"));
            action_state(b)
        }),
        ("actionable", "set_action_target_value", |s, _| {
            let Subject::Actionable(b) = s else {
                unreachable!()
            };
            let _ = b.set_action_target_value(int32(3));
            let _ = b.set_action_target_value(int32(3));
            action_state(b)
        }),
        ("actionable", "set_action_target_value named", |s, log| {
            let Subject::Actionable(b) = s else {
                unreachable!()
            };
            let _ = b.set_action_name(Some("app.x"));
            log.take();
            let _ = b.set_action_target_value(int32(3));
            let _ = b.set_action_target_value(int32(3));
            action_state(b)
        }),
        ("actionable", "set_detailed_action_name", |s, _| {
            let Subject::Actionable(b) = s else {
                unreachable!()
            };
            let _ = b.set_detailed_action_name(Some("app.x::y"));
            action_state(b)
        }),
        ("actionable", "set_action_target", |s, _| {
            let Subject::Actionable(b) = s else {
                unreachable!()
            };
            let _ = b.set_action_target_value(int32(5));
            action_state(b)
        }),
        ("actionable", "clear action name", |s, log| {
            let Subject::Actionable(b) = s else {
                unreachable!()
            };
            let _ = b.set_action_name(Some("app.x"));
            log.take();
            let _ = b.set_action_name(None);
            action_state(b)
        }),
        ("actionable", "getters", |s, _| {
            let Subject::Actionable(b) = s else {
                unreachable!()
            };
            action_state(b)
        }),
        ("misc", "set_alignment", |s, _| {
            let Subject::Misc(a) = s else { unreachable!() };
            let _ = a.misc().set_alignment(0.25, 0.75);
            let _ = a.misc().set_alignment(0.25, 0.75);
            misc_state(a)
        }),
        ("misc", "set_padding", |s, _| {
            let Subject::Misc(a) = s else { unreachable!() };
            a.misc().set_padding(3, 4);
            a.misc().set_padding(3, 4);
            misc_state(a)
        }),
        ("misc", "arrow set", |s, _| {
            let Subject::Misc(a) = s else { unreachable!() };
            a.set(ArrowType::Down, FrameShadowType::In);
            a.set(ArrowType::Down, FrameShadowType::In);
            misc_state(a)
        }),
        ("misc", "getters", |s, _| {
            let Subject::Misc(a) = s else { unreachable!() };
            misc_state(a)
        }),
        ("separator", "set_orientation", |s, _| {
            let Subject::Separator(w) = s else {
                unreachable!()
            };
            let _ = w.set_orientation(BoxOrientation::Vertical);
            let _ = w.set_orientation(BoxOrientation::Vertical);
            orientation(w.orientation()).to_string()
        }),
        ("separator", "getters", |s, _| {
            let Subject::Separator(w) = s else {
                unreachable!()
            };
            orientation(w.orientation()).to_string()
        }),
        ("color", "set_rgba", |s, _| {
            let Subject::Color(c) = s else { unreachable!() };
            let rgba = GdkRgba {
                red: 0.0,
                green: 0.0,
                blue: 1.0,
                alpha: 0.5,
            };
            let _ = c.set_rgba(rgba);
            let _ = c.set_rgba(rgba);
            color_state(c)
        }),
        ("color", "set_use_alpha", |s, _| {
            let Subject::Color(c) = s else { unreachable!() };
            let _ = c.set_use_alpha(true);
            let _ = c.set_use_alpha(true);
            color_state(c)
        }),
        ("color", "set_alpha", |s, _| {
            let Subject::Color(c) = s else { unreachable!() };
            let _ = c.set_alpha(1000);
            let _ = c.set_alpha(1000);
            color_state(c)
        }),
        ("color", "set_title", |s, _| {
            let Subject::Color(c) = s else { unreachable!() };
            let _ = c.set_title(Some("T"));
            let _ = c.set_title(Some("T"));
            color_state(c)
        }),
        ("color", "set_color", |s, _| {
            let Subject::Color(c) = s else { unreachable!() };
            let color = GdkColor {
                pixel: 0,
                red: 0,
                green: u16::MAX,
                blue: 0,
            };
            let _ = c.set_color(color);
            let _ = c.set_color(color);
            color_state(c)
        }),
        ("color", "getters", |s, _| {
            let Subject::Color(c) = s else { unreachable!() };
            color_state(c)
        }),
        ("font", "set_font_name", |s, _| {
            let Subject::Font(f) = s else { unreachable!() };
            let _ = f.set_font_name("Serif 9");
            let _ = f.set_font_name("Serif 9");
            font_state(f)
        }),
        ("font", "set_show_size", |s, _| {
            let Subject::Font(f) = s else { unreachable!() };
            let _ = f.set_show_size(false);
            let _ = f.set_show_size(false);
            font_state(f)
        }),
        ("font", "set_show_style", |s, _| {
            let Subject::Font(f) = s else { unreachable!() };
            let _ = f.set_show_style(false);
            let _ = f.set_show_style(false);
            font_state(f)
        }),
        ("font", "set_use_font", |s, _| {
            let Subject::Font(f) = s else { unreachable!() };
            let _ = f.set_use_font(true);
            let _ = f.set_use_font(true);
            font_state(f)
        }),
        ("font", "set_use_size", |s, _| {
            let Subject::Font(f) = s else { unreachable!() };
            let _ = f.set_use_size(true);
            let _ = f.set_use_size(true);
            font_state(f)
        }),
        ("font", "set_title", |s, _| {
            let Subject::Font(f) = s else { unreachable!() };
            let _ = f.set_title(Some("T"));
            let _ = f.set_title(Some("T"));
            font_state(f)
        }),
        ("font", "getters", |s, _| {
            let Subject::Font(f) = s else { unreachable!() };
            font_state(f)
        }),
    ]
}

fn sweep_classes(classes: &'static [&'static str], title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (class, name, run) in members()
                .into_iter()
                .filter(|(c, _, _)| classes.contains(c))
            {
                let subject = Subject::make(class);
                let _placed = scene.place(&subject.owned(), phase);
                let log = Log::default();
                subject.watch(&log);
                let result = run(&subject, &log);
                let got = format!("{result}|{}", log.take());
                let gtk = table.want(&format!("{class}.{}|{name}", phase.label()));
                let want = match (phase, class) {
                    (Phase::Destroyed, "color") => COLOR_DEFAULT,
                    (Phase::Destroyed, "font") => FONT_DEFAULT,
                    (Phase::Destroyed, _) => {
                        destroyed_or(&DESTROYED_ROWS, &format!("{class}|{name}"), gtk)
                    }
                    _ => gtk,
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn actionable_members_act_like_gtk_in_every_phase() {
    sweep_classes(&["actionable"], "actionable members");
}

#[test]
fn misc_arrow_and_separator_members_act_like_gtk_in_every_phase() {
    sweep_classes(&["misc", "separator"], "misc, arrow and separator members");
}

#[test]
fn color_button_members_act_like_gtk_in_every_phase() {
    sweep_classes(&["color"], "color button members");
}

#[test]
fn font_button_members_act_like_gtk_in_every_phase() {
    sweep_classes(&["font"], "font button members");
}

fn show(subject: &Subject, name: &str) -> String {
    match subject {
        Subject::Actionable(b) => b.get_action_name().unwrap_or_else(|| "null".to_owned()),
        Subject::Misc(a) => match name {
            "xalign" => format!("{:.3}", a.misc().get_alignment().0),
            "xpad" => a.misc().get_padding().0.to_string(),
            _ => ["up", "down", "left", "right", "none"][arrow_code(a.arrow_type()) as usize]
                .to_owned(),
        },
        Subject::Separator(w) => {
            ["horizontal", "vertical"][orientation(w.orientation()) as usize].to_owned()
        }
        Subject::Color(c) => match name {
            "use-alpha" => c.get_use_alpha().to_string(),
            "title" => c.get_title().unwrap_or_else(|| "null".to_owned()),
            "alpha" => c.get_alpha().to_string(),
            _ => "<show-editor>".to_owned(),
        },
        Subject::Font(f) => match name {
            "font-name" => f.font_name().to_string(),
            "show-size" => f.show_size().to_string(),
            "show-style" => f.show_style().to_string(),
            "use-font" => f.use_font().to_string(),
            "use-size" => f.use_size().to_string(),
            _ => f.title().unwrap_or_else(|| "null".to_owned()),
        },
        Subject::Model(m) => match m.get_property(name) {
            Ok(ModelButtonValue::Bool(value)) => value.to_string(),
            Ok(ModelButtonValue::Text(value)) => value.unwrap_or_else(|| "null".to_owned()),
            _ => "?".to_owned(),
        },
    }
}

fn write(subject: &Subject, name: &str) {
    match subject {
        Subject::Actionable(b) => {
            let value = ActionablePropertyValue::Name(Some("app.x".to_owned()));
            let _ = b.set_action_property(ActionableProperty::ActionName, value);
        }
        Subject::Misc(a) => {
            let _ = match name {
                "xalign" => a.misc().set_property("xalign", MiscValue::Fraction(0.25)),
                "xpad" => a.misc().set_property("xpad", MiscValue::Pixels(3)),
                _ => a.set_property(
                    "arrow-type",
                    hex_toolkit::misc::ArrowValue::Direction(ArrowType::Left),
                ),
            };
        }
        Subject::Separator(w) => {
            let _ = w.set_orientation(BoxOrientation::Vertical);
        }
        Subject::Color(c) => {
            use hex_toolkit::color_chooser::ColorControlValue as V;
            let value = match name {
                "use-alpha" => V::Bool(true),
                "title" => V::String(Some("T".to_owned())),
                "show-editor" => V::Bool(true),
                _ => V::Alpha(1000),
            };
            let _ = c.set_property(name, value);
        }
        Subject::Font(f) => {
            use hex_toolkit::font_chooser::{FontButtonProperty as P, FontButtonValue as V};
            let (property, value) = match name {
                "font-name" => (P::FontName, V::Text(Some("Serif 9".to_owned()))),
                "show-size" => (P::ShowSize, V::Boolean(false)),
                "show-style" => (P::ShowStyle, V::Boolean(false)),
                "use-font" => (P::UseFont, V::Boolean(true)),
                "use-size" => (P::UseSize, V::Boolean(true)),
                _ => (P::Title, V::Text(Some("T".to_owned()))),
            };
            let _ = f.set_property(property, value);
        }
        Subject::Model(m) => {
            let value = match name {
                "text" => ModelButtonValue::Text(Some("T".to_owned())),
                "menu-name" => ModelButtonValue::Text(Some("sub".to_owned())),
                _ => ModelButtonValue::Bool(true),
            };
            let _ = m.set_property(name, value);
        }
    }
}

const PROPERTIES: [(&str, &str); 21] = [
    ("actionable", "action-name"),
    ("misc", "xalign"),
    ("misc", "xpad"),
    ("misc", "arrow-type"),
    ("separator", "orientation"),
    ("color", "use-alpha"),
    ("color", "title"),
    ("color", "alpha"),
    ("font", "font-name"),
    ("font", "show-size"),
    ("font", "show-style"),
    ("font", "use-font"),
    ("font", "use-size"),
    ("font", "title"),
    ("model", "text"),
    ("model", "active"),
    ("model", "centered"),
    ("model", "iconic"),
    ("model", "inverted"),
    ("model", "menu-name"),
    ("model", "use-markup"),
];

#[test]
fn simple_control_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("simple control properties");
        for phase in Phase::ALL {
            for (class, name) in PROPERTIES {
                let subject = Subject::make(class);
                let _placed = scene.place(&subject.owned(), phase);
                let log = Log::default();
                subject.watch(&log);
                let default = show(&subject, name);
                write(&subject, name);
                let after = show(&subject, name);
                let first = log.take();
                write(&subject, name);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let key = format!("{class}.{}|prop:{name}", phase.label());
                let want = if phase != Phase::Destroyed {
                    table.want(&key).to_owned()
                } else if table.want(&key).starts_with("skipped") {
                    // The live default, refused and silent (GTK crashes on these writes).
                    let live = format!("{class}.unrealized|prop:{name}");
                    refused(table.want(&live))
                } else {
                    refused(table.want(&key))
                };
                sweep.check(&key, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

type Boundary = fn(&Subject) -> String;

fn boundaries() -> Vec<(&'static str, Boundary)> {
    vec![
        ("misc set_alignment out of range", |s| {
            let Subject::Misc(a) = s else { unreachable!() };
            let _ = a.misc().set_alignment(2.0, -1.0);
            misc_state(a)
        }),
        ("misc set_padding negative", |s| {
            let Subject::Misc(a) = s else { unreachable!() };
            a.misc().set_padding(-3, -4);
            misc_state(a)
        }),
        ("misc xalign prop out of range", |s| {
            let Subject::Misc(a) = s else { unreachable!() };
            let _ = a.misc().set_property("xalign", MiscValue::Fraction(2.0));
            misc_state(a)
        }),
        ("actionable set_action_name empty", |s| {
            let Subject::Actionable(b) = s else {
                unreachable!()
            };
            let _ = b.set_action_name(Some(""));
            action_state(b)
        }),
        ("font set_font_name empty", |s| {
            let Subject::Font(f) = s else { unreachable!() };
            let _ = f.set_font_name("");
            font_state(f)
        }),
    ]
}

#[test]
fn simple_control_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("simple control boundaries");
        for (name, run) in boundaries() {
            let class = name.split(' ').next().unwrap_or_default();
            let subject = Subject::make(class);
            let log = Log::default();
            subject.watch(&log);
            let got = format!("{}|{}", run(&subject), log.take());
            sweep.check(
                name,
                "boundary",
                got.as_str(),
                table.want(&format!("boundary|{name}")),
            );
        }
        let subject = Subject::make("misc");
        let Subject::Misc(arrow) = &subject else {
            unreachable!()
        };
        arrow.misc().set_padding(3, 4);
        let log = Log::default();
        subject.watch(&log);
        arrow.misc().set_padding(-1, 4);
        let got = format!("{}|{}", misc_state(arrow), log.take());
        let key = "boundary|misc set_padding negative after";
        sweep.check(key, "boundary", got.as_str(), table.want(key));
        sweep.finish();
    });
}

#[test]
fn simple_control_constructors_build_what_gtk_builds() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("simple control constructors");
        let separator = Separator::new;
        let rows = [
            (
                "separator new",
                format!(
                    "GtkSeparator {}",
                    orientation(separator(BoxOrientation::Vertical).orientation())
                ),
            ),
            (
                "arrow new",
                misc_state(&Arrow::new(ArrowType::Right, FrameShadowType::None)),
            ),
            ("color new", color_state(&ColorButton::new().unwrap())),
            (
                "color new_with_color",
                color_state(
                    &ColorButton::new_with_color(GdkColor {
                        pixel: 0,
                        red: u16::MAX,
                        green: 0,
                        blue: 0,
                    })
                    .unwrap(),
                ),
            ),
            (
                "font new",
                font_state(&FontButton::new(fixture_font_map()).unwrap()),
            ),
            (
                "font new_with_font",
                font_state(&FontButton::new_with_font(fixture_font_map(), "Monospace 10").unwrap()),
            ),
        ];
        for (name, got) in rows {
            sweep.check(
                name,
                "ctor",
                got.as_str(),
                table.want(&format!("ctor|{name}")),
            );
        }
        let area = DrawingArea::new();
        let widget = area.widget();
        let got = format!(
            "GtkDrawingArea {} {} {}",
            b01(widget.get_has_window()),
            b01(widget.can_focus()),
            b01(widget.is_visible())
        );
        sweep.check(
            "drawing area new",
            "ctor",
            got.as_str(),
            table.want("ctor|drawing area new"),
        );
        let model = ModelButton::new().unwrap();
        let flag = |name| match model.get_property(name) {
            Ok(ModelButtonValue::Bool(value)) => b01(value),
            _ => "?",
        };
        let text = match model.get_property("text") {
            Ok(ModelButtonValue::Text(value)) => value.unwrap_or_else(|| "null".to_owned()),
            _ => "?".to_owned(),
        };
        let got = format!(
            "{text} {} {} {} {} {}",
            flag("active"),
            flag("centered"),
            flag("iconic"),
            flag("inverted"),
            flag("use-markup")
        );
        sweep.check(
            "model new",
            "ctor",
            got.as_str(),
            table.want("ctor|model new"),
        );
        sweep.finish();
    });
}
