//! Module: hex_toolkit.tests.verify_gtk.k07.style_props
//! Purpose: Sweep the GtkWidget style properties of a mapped label's style context
//! (get_style_property for every one, default and with a provider overriding three, get_style
//! for a pair) and the context's lookup_icon_set against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/style_props.out (V/probes/gtk-k07/style_props.c). GTK's Adwaita theme
//! sets the text handle sizes; HexTk loads no theme, so those two compare with the
//! GtkWidget defaults.

use crate::gtk_k07_support::{KEY_FIELDS, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::css::CssProvider;
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::style_values::StyleValue;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/style_props.out");
const CSS: &str = "label { -GtkWidget-focus-line-width: 3; -GtkWidget-interior-focus: false; \
    -GtkWidget-cursor-aspect-ratio: 0.25; }";
const FLOATS: [&str; 1] = ["cursor-aspect-ratio"];
/// Adwaita's gtk.css sets these (20 and 24); the GtkWidget defaults are 16 and 20.
const THEMED: [(&str, &str); 2] = [("text-handle-width", "16"), ("text-handle-height", "20")];

fn show(name: &str, value: StyleValue) -> String {
    match value {
        StyleValue::Number(number) if FLOATS.contains(&name) => format!("{number:.3}"),
        StyleValue::Number(number) => format!("{}", number as i64),
        StyleValue::Bool(value) => value.to_string(),
        StyleValue::Text(text) => text
            .bytes()
            .map(|byte| {
                if byte.is_ascii_graphic() || byte == b' ' {
                    (byte as char).to_string()
                } else {
                    format!("\\{byte:03o}")
                }
            })
            .collect(),
        StyleValue::Object(_) | StyleValue::Color(_) => "null".to_owned(),
        other => format!("<{other:?}>"),
    }
}

fn sweep_step(rows: &mut Rows, context: &StyleContext, table: &ProbeTable, step: &str) {
    for (key, _) in table.rows() {
        let Some((name, row_step)) = key.split_once('|') else {
            continue;
        };
        if row_step != step {
            continue;
        }
        let value = context.get_style_property(name).map_or_else(
            |error| format!("error {error:?}"),
            |value| show(name, value),
        );
        match THEMED.iter().find(|(themed, _)| *themed == name) {
            Some((_, default)) => assert_eq!(value, *default, "{name} default"),
            None => rows.push(name, step, value),
        }
    }
}

#[test]
#[ignore = "open bug: GtkWidget's own style properties (focus-line-width, interior-focus, text handles and 14 more) are not installed on HexTk's base widget class, and CSS -GtkWidget-* declarations are parsed but never resolved into style property values"]
fn widget_style_properties_default_and_override_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let label = Label::new("k07");
    let owned = OwnedWidget::new(label.clone());
    let _placed = scene.place(&owned, Phase::Mapped);
    let context = label.widget().get_style_context().unwrap();
    let mut sweep = Sweep::new("style properties");
    let mut rows = Rows::default();
    sweep_step(&mut rows, &context, &table, "default");
    let provider = CssProvider::new();
    provider
        .load_from_data(CSS, STYLE_PROVIDER_PRIORITY_USER)
        .unwrap();
    context.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
    sweep_step(&mut rows, &context, &table, "overridden");
    let pair = context
        .get_style(&["focus-line-width", "focus-padding"])
        .unwrap()
        .into_iter()
        .map(|value| show("", value))
        .collect::<Vec<_>>()
        .join(" ");
    rows.push("get_style", "pair", pair);
    rows.push(
        "lookup_icon_set",
        "missing",
        if context.lookup_icon_set("k07-missing").is_some() {
            "set"
        } else {
            "null"
        },
    );
    rows.compare(&mut sweep, &table);
    sweep.finish();
}
