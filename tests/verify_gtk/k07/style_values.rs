//! Module: hex_toolkit.tests.verify_gtk.k07.style_values
//! Purpose: Sweep the GtkStyleContext value queries (color, background, border colour, border,
//! padding, margin, font, get_property, lookup_color) for the current and another state, and
//! the members of a label's own context while mapped and after the label's destroy, against
//! GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/style_values.out (V/probes/gtk-k07/style_values.c): a window > label
//! path (object names window and label) with one application provider. GTK keeps CSS sections
//! only for the inspector, so its get_section rows are null; HexTk keeps them (named below).

use crate::gtk_k07_support::{KEY_FIELDS, Rows, flag, show_border, show_color};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::css::{CssBorderStyle, CssProvider};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::style_context::{
    STYLE_PROVIDER_PRIORITY_APPLICATION, StyleContext, StyleEnvironment, StylePropertyValue,
};
use hex_toolkit::text_attributes::{TextAttributeKey, TextFontDescriptionValue};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::{WidgetPath, WidgetPathState, WidgetPathTypes};

const TABLE: &str = include_str!("probes/style_values.out");
const CSS: &str = "@define-color k07_color #abcdef;\n\
    @define-color k07_alias @k07_color;\n\
    label { color: #102030; background-color: #405060; border: 3px solid #708090;\n\
      padding: 4px 5px 6px 7px; margin: 1px 2px 3px 4px; border-radius: 5px; opacity: 0.5;\n\
      min-width: 11px; min-height: 12px; font: italic bold 13px \"DejaVu Sans\"; }\n\
    label:hover { color: #00ff00; border-top-width: 9px; }\n\
    label.k07 { background-color: #ff0000; }\n";
const PROPERTIES: [&str; 10] = [
    "opacity",
    "min-width",
    "min-height",
    "border-radius",
    "font-size",
    "border-top-width",
    "border-left-width",
    "padding-left",
    "margin-bottom",
    "border-top-style",
];
/// The fields gtk_css_style_get_pango_font sets (no gravity, variations or features).
const CSS_FONT_FIELDS: [TextAttributeKey; 6] = [
    TextAttributeKey::Family,
    TextAttributeKey::Style,
    TextAttributeKey::Variant,
    TextAttributeKey::Weight,
    TextAttributeKey::Stretch,
    TextAttributeKey::Size,
];
/// GTK drops CSS sections unless the inspector asks to keep them, so get_section is null;
/// HexTk keeps the section of every declaration.
const SECTIONS_KEPT: [&str; 3] = ["color", "padding-left", "border-top-color"];

fn provider() -> CssProvider {
    let provider = CssProvider::new();
    provider
        .load_from_data(CSS, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .unwrap();
    provider
}

fn path_context() -> StyleContext {
    let display = GdkDisplay::new(":gtk-k07-values").unwrap();
    let screen = GdkScreen::new(&display, 0, ":gtk-k07-values.0").unwrap();
    let context = StyleContext::new_for_screen(&screen, &StyleEnvironment::new()).unwrap();
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let path = WidgetPath::new();
    path.append_type(&types.register("GtkWindow", Some(&widget)).unwrap())
        .unwrap();
    path.append_type(&types.register("GtkLabel", Some(&widget)).unwrap())
        .unwrap();
    path.iter_set_object_name(0, Some("window")).unwrap();
    path.iter_set_object_name(1, Some("label")).unwrap();
    context.set_path(&path).unwrap();
    context
}

fn font(context: &StyleContext, state: WidgetPathState) -> String {
    match context.get_font(state).unwrap() {
        Some(font) => TextFontDescriptionValue::new(font, &CSS_FONT_FIELDS)
            .unwrap()
            .to_description_string(),
        None => "null".to_owned(),
    }
}

/// GtkBorderStyle's value of a CSS border style.
fn border_style(style: CssBorderStyle) -> i32 {
    match style {
        CssBorderStyle::None => 0,
        CssBorderStyle::Solid => 1,
        CssBorderStyle::Inset => 2,
        CssBorderStyle::Outset => 3,
        CssBorderStyle::Hidden => 4,
        CssBorderStyle::Dotted => 5,
        CssBorderStyle::Dashed => 6,
        CssBorderStyle::Double => 7,
        CssBorderStyle::Groove => 8,
        CssBorderStyle::Ridge => 9,
    }
}

/// The GValue GTK returns: doubles for opacity and font-size, integers for lengths.
fn property(value: StylePropertyValue, name: &str) -> String {
    match value {
        StylePropertyValue::Number(number) => format!("{number:.3}"),
        StylePropertyValue::Length(length) if name == "font-size" => format!("{length:.3}"),
        StylePropertyValue::Length(length) => format!("{}", length as i32),
        StylePropertyValue::BorderStyle(style) => border_style(style).to_string(),
        other => format!("<{other:?}>"),
    }
}

fn queries(rows: &mut Rows, context: &StyleContext, step: &str, state: WidgetPathState) {
    rows.push(
        "get_color",
        step,
        show_color(&context.get_color(state).unwrap()),
    );
    rows.push(
        "get_background_color",
        step,
        show_color(&context.get_background_color(state).unwrap()),
    );
    rows.push(
        "get_border_color",
        step,
        show_color(&context.get_border_color(state).unwrap()),
    );
    rows.push(
        "get_border",
        step,
        show_border(&context.get_border(state).unwrap()),
    );
    rows.push(
        "get_padding",
        step,
        show_border(&context.get_padding(state).unwrap()),
    );
    rows.push(
        "get_margin",
        step,
        show_border(&context.get_margin(state).unwrap()),
    );
    rows.push("get_font", step, font(context, state));
    for name in PROPERTIES {
        let value = context.get_property(name, state).unwrap();
        rows.push(
            "get_property",
            &format!("{step} {name}"),
            property(value, name),
        );
    }
}

#[test]
fn value_queries_resolve_the_provider_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("StyleContext value queries");
    let mut rows = Rows::default();
    let provider = provider();
    let c = path_context();
    c.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_APPLICATION);
    queries(&mut rows, &c, "normal", c.get_state());
    queries(&mut rows, &c, "hover", WidgetPathState::PRELIGHT);
    rows.push(
        "get_state",
        "after queries",
        format!("0x{:x}", c.get_state().bits()),
    );
    c.add_class("k07").unwrap();
    rows.push(
        "get_background_color",
        "class",
        show_color(&c.get_background_color(c.get_state()).unwrap()),
    );
    c.set_state_flags(WidgetPathState::PRELIGHT);
    rows.push(
        "get_color",
        "state set",
        show_color(&c.get_color(c.get_state()).unwrap()),
    );
    c.set_state_flags(WidgetPathState::NORMAL);
    for name in ["k07_color", "k07_alias", "missing"] {
        let found = c.lookup_color(name).unwrap();
        let value = match found {
            Some(color) => format!("true {}", show_color(&color)),
            None => "false -".to_owned(),
        };
        rows.push("lookup_color", name, value);
    }
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &[
            "get_color",
            "get_background_color",
            "get_border_color",
            "get_border",
            "get_padding",
            "get_margin",
            "get_font",
            "get_property",
            "lookup_color",
        ],
        &[],
    );
    for name in SECTIONS_KEPT {
        let key = format!("get_section|{name}");
        sweep.check(&key, "gtk", table.want(&key), "null");
        sweep.check(&key, "hextk", c.get_section(name).unwrap().is_some(), true);
    }
    sweep.check(
        "get_section|outline-color",
        "unset",
        c.get_section("outline-color").unwrap().is_none(),
        table.want("get_section|outline-color") == "null",
    );
    sweep.finish();
}

#[test]
fn widget_context_answers_like_gtk_mapped_and_after_destroy() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("StyleContext of a label");
    let mut rows = Rows::default();
    let provider = provider();
    let label = Label::new("k07");
    let owned = OwnedWidget::new(label.clone());
    let _placed = scene.place(&owned, Phase::Mapped);
    let widget = label.widget();
    let lc = widget.get_style_context().unwrap();
    lc.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_APPLICATION);
    for step in ["mapped", "destroyed"] {
        if step == "destroyed" {
            widget.destroy();
        }
        let color = |context: &StyleContext| {
            context
                .get_color(context.get_state())
                .map_or_else(|error| format!("{error:?}"), |color| show_color(&color))
        };
        rows.push("widget get_color", step, color(&lc));
        rows.push(
            "widget get_state",
            step,
            format!("0x{:x}", lc.get_state().bits()),
        );
        let added = lc.add_class("k07");
        sweep.check("widget add_class", step, added.is_ok(), true);
        rows.push("widget add_class", step, flag(lc.has_class("k07")));
        rows.push(
            "widget get_background_color",
            step,
            lc.get_background_color(lc.get_state())
                .map_or_else(|error| format!("{error:?}"), |color| show_color(&color)),
        );
        lc.remove_class("k07");
        rows.push("widget remove_class", step, flag(lc.has_class("k07")));
        lc.set_state_flags(WidgetPathState::PRELIGHT);
        rows.push(
            "widget set_state",
            step,
            format!("0x{:x}", lc.get_state().bits()),
        );
        rows.push("widget get_color hover", step, color(&lc));
        lc.set_state_flags(WidgetPathState::from_bits(widget.get_state_flags().bits()).unwrap());
        rows.push(
            "widget get_path",
            step,
            if lc.get_path().is_some() {
                "path"
            } else {
                "null"
            },
        );
        rows.push(
            "widget get_parent",
            step,
            if lc.get_parent().is_some() {
                "context"
            } else {
                "null"
            },
        );
    }
    rows.compare(&mut sweep, &table);
    sweep.finish();
}
