//! Module: hex_toolkit.tests.verify_gtk.k06.renderer_props
//! Purpose: Sweep every property of the cell renderer classes (default, round trip, notify of
//! a write and of an equal second write) alone, in a mapped tree view column and orphaned by
//! that view's destroy, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/renderer_props.out (V/probes/gtk-k06/renderer_props.c) lists, per
//! state, class and property, the probe's type, default, the sample it wrote, the value read
//! back and both notify lists; each row here writes the same sample through the renderer's
//! generic property API on a fresh renderer. Base GtkCellRenderer properties run on the text
//! renderer; every other class lists its own properties.

use crate::fixture::on_scenario_stack;
use crate::gtk_k06_support::{
    CellNotes, RENDERER_STATES, mode_of, place_renderer, renderer_of, show_cell,
};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{CellRenderer, CellValue};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::text_attributes::TextFontDescriptionValue;

const TABLE: &str = include_str!("probes/renderer_props.out");
const KEY_FIELDS: usize = 3;
/// GTK reads write-only properties as nothing; the probe prints them "wo".
const WRITE_ONLY: &str = "wo";
/// The probe skips GTK's second language write, which crashes (see renderer_props.c).
const NOT_WRITTEN: &str = "n/a";
const RED: GdkRgba = GdkRgba::new(1.0, 0.0, 0.0, 1.0);
const RED_COLOR: u16 = u16::MAX;

const BASE: [&str; 16] = [
    "mode",
    "visible",
    "sensitive",
    "xalign",
    "yalign",
    "xpad",
    "ypad",
    "width",
    "height",
    "is-expander",
    "is-expanded",
    "cell-background",
    "cell-background-gdk",
    "cell-background-rgba",
    "cell-background-set",
    "editing",
];
const TEXT_COLOURS: [&str; 8] = [
    "background",
    "foreground",
    "background-gdk",
    "foreground-gdk",
    "background-rgba",
    "foreground-rgba",
    "background-set",
    "foreground-set",
];
const TEXT_FONT: [&str; 16] = [
    "font",
    "font-desc",
    "family",
    "style",
    "variant",
    "weight",
    "stretch",
    "size",
    "size-points",
    "family-set",
    "style-set",
    "variant-set",
    "weight-set",
    "stretch-set",
    "size-set",
    "scale",
];

/// The probe's sample as the HexTk value of the property's type.
fn sample_value(kind: &str, sample: &str, default: Option<&CellValue>) -> CellValue {
    match kind {
        "bool" => CellValue::Bool(sample == "true"),
        "int" => CellValue::I32(sample.parse().unwrap()),
        "enum" => {
            let number = sample.parse().unwrap();
            if matches!(default, Some(CellValue::Mode(_))) {
                CellValue::Mode(mode_of(number))
            } else {
                CellValue::I32(number)
            }
        }
        "uint" => CellValue::U32(sample.parse().unwrap()),
        "flags" => {
            CellValue::U32(u32::from_str_radix(sample.trim_start_matches("0x"), 16).unwrap())
        }
        "float" => CellValue::F32(sample.parse().unwrap()),
        "double" => CellValue::F64(sample.parse().unwrap()),
        "string" => CellValue::String(Some(sample.to_owned())),
        _ if sample.starts_with("rgb") => CellValue::Rgba(Some(RED)),
        _ if sample.contains(',') => CellValue::Color(Some(GdkColor {
            pixel: 0,
            red: RED_COLOR,
            green: 0,
            blue: 0,
        })),
        _ => {
            CellValue::FontDescription(Some(TextFontDescriptionValue::from_string(sample).unwrap()))
        }
    }
}

fn read(renderer: &CellRenderer, name: &str, kind: &str, want_default: &str) -> String {
    match renderer.get_property(name) {
        Ok(value) => show_cell(&value, kind),
        Err(_) if want_default == WRITE_ONLY => WRITE_ONLY.to_owned(),
        Err(error) => format!("error {error:?}"),
    }
}

/// One probe row on a fresh renderer in its state.
fn run_row(scene: &Scene, state: &str, class: &str, name: &str, want: &str) -> String {
    let fields: Vec<&str> = want.split('|').collect();
    let (kind, want_default) = (fields[0], fields[1]);
    let renderer = renderer_of(class);
    let _placed = place_renderer(scene, &renderer, state);
    let default = read(&renderer, name, kind, want_default);
    if fields[2] == "skip" {
        return format!("{kind}|{default}|skip");
    }
    let sample = fields[2];
    let typed_default = renderer.get_property(name).ok();
    let value = sample_value(kind, sample, typed_default.as_ref());
    let notes = CellNotes::watch(&renderer);
    let written = renderer.set_property(name, value.clone());
    let after = read(&renderer, name, kind, want_default);
    let first = notes.take();
    let same = if fields[5] == NOT_WRITTEN {
        NOT_WRITTEN.to_owned()
    } else {
        let _ = renderer.set_property(name, value);
        notes.take()
    };
    let refused = written
        .err()
        .map_or(String::new(), |error| format!(" ({error:?})"));
    format!("{kind}|{default}|{sample}|{after}|{first}|{same}{refused}")
}

fn sweep_rows(title: &'static str, select: fn(&str, &str) -> bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (key, want) in table.rows() {
            let fields: Vec<&str> = key.split('|').collect();
            let (state, class, name) = (fields[0], fields[1], fields[2]);
            if !RENDERER_STATES.contains(&state) || !select(class, name) {
                continue;
            }
            let got = run_row(&scene, state, class, name, want);
            sweep.check(&format!("{class} {name}"), state, got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn renderer_base_properties_round_trip_and_notify_like_gtk_alone_viewed_and_orphaned() {
    sweep_rows("renderer base properties", |class, name| {
        class == "text" && BASE.contains(&name)
    });
}

#[test]
fn text_renderer_colour_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("text renderer colours", |class, name| {
        class == "text" && TEXT_COLOURS.contains(&name)
    });
}

#[test]
fn text_renderer_font_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("text renderer fonts", |class, name| {
        class == "text" && TEXT_FONT.contains(&name)
    });
}

const TEXT_LAYOUT: [&str; 9] = [
    "single-paragraph-mode",
    "width-chars",
    "max-width-chars",
    "wrap-width",
    "alignment",
    "align-set",
    "ellipsize",
    "ellipsize-set",
    "wrap-mode",
];
const TEXT_DECORATION: [&str; 9] = [
    "strikethrough",
    "strikethrough-set",
    "underline",
    "underline-set",
    "rise",
    "rise-set",
    "language",
    "language-set",
    "scale-set",
];

#[test]
fn text_renderer_content_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("text renderer content", |class, name| {
        class == "text"
            && ![
                &BASE[..],
                &TEXT_COLOURS,
                &TEXT_FONT,
                &TEXT_LAYOUT,
                &TEXT_DECORATION,
            ]
            .iter()
            .any(|group| group.contains(&name))
    });
}

#[test]
fn text_renderer_layout_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("text renderer layout", |class, name| {
        class == "text" && TEXT_LAYOUT.contains(&name)
    });
}

#[test]
fn text_renderer_decoration_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("text renderer decoration", |class, name| {
        class == "text" && TEXT_DECORATION.contains(&name)
    });
}

#[test]
fn toggle_renderer_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("toggle renderer properties", |class, _| class == "toggle");
}

#[test]
fn pixbuf_renderer_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("pixbuf renderer properties", |class, _| class == "pixbuf");
}

#[test]
fn progress_renderer_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("progress renderer properties", |class, _| {
        class == "progress"
    });
}

#[test]
fn spinner_renderer_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("spinner renderer properties", |class, _| class == "spinner");
}

#[test]
fn accel_renderer_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("accel renderer properties", |class, _| class == "accel");
}

#[test]
fn combo_renderer_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("combo renderer properties", |class, _| class == "combo");
}

#[test]
fn spin_renderer_properties_round_trip_and_notify_like_gtk() {
    sweep_rows("spin renderer properties", |class, _| class == "spin");
}
