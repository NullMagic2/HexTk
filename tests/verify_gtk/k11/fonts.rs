//! Module: hex_toolkit.tests.verify_gtk.k11.fonts
//! Purpose: Sweep GtkFontChooserWidget through GtkFontChooser (font, description, family, face,
//! size, preview, level, language, filter and their notifies) in every phase, font-activated
//! steps, the tweak action, GtkFontChooserDialog, GtkFontSelection and GtkFontSelectionDialog.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/fonts.out (V/probes/gtk-k11/fonts.c, fontconfig limited to
//! four DejaVu faces). The Rust map holds the same faces plus Pango's alias families (Sans, Serif,
//! Monospace, System-ui) with their Regular face; Pango's synthesized extra faces are not listed.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{SignalCase, check_signal};
use crate::gtk_k11_support::{KEY_FIELDS, Stage};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::font::Font;
use hex_toolkit::font_chooser::{
    FontChooser, FontChooserDialog, FontChooserLevel, FontChooserProperty, FontChooserValue,
    FontChooserWidget, FontFace, FontFilter, FontMap, FontSelection, FontSelectionDialog,
};
use hex_toolkit::text_attributes::{TextFontDescription, TextFontDescriptionValue, TextFontStyle};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/fonts.out");
const DEJAVU: &str = "/usr/share/fonts/truetype/dejavu";
const BOLD_WEIGHT: i32 = 700;
/// (file, family, face, weight, style): the probe's fonts4/ faces and Pango's alias families.
const FACES: [(&str, &str, &str, i32, TextFontStyle); 8] = [
    (
        "DejaVuSans.ttf",
        "DejaVu Sans",
        "Book",
        400,
        TextFontStyle::Normal,
    ),
    (
        "DejaVuSans-Bold.ttf",
        "DejaVu Sans",
        "Bold",
        BOLD_WEIGHT,
        TextFontStyle::Normal,
    ),
    (
        "DejaVuSans-Oblique.ttf",
        "DejaVu Sans",
        "Oblique",
        400,
        TextFontStyle::Oblique,
    ),
    (
        "DejaVuSerif.ttf",
        "DejaVu Serif",
        "Book",
        400,
        TextFontStyle::Normal,
    ),
    (
        "DejaVuSans.ttf",
        "Monospace",
        "Regular",
        400,
        TextFontStyle::Normal,
    ),
    (
        "DejaVuSans.ttf",
        "Sans",
        "Regular",
        400,
        TextFontStyle::Normal,
    ),
    (
        "DejaVuSerif.ttf",
        "Serif",
        "Regular",
        400,
        TextFontStyle::Normal,
    ),
    (
        "DejaVuSans.ttf",
        "System-ui",
        "Regular",
        400,
        TextFontStyle::Normal,
    ),
];
const MEMBERS: [&str; 12] = [
    "defaults",
    "set_font serif",
    "set_font bold",
    "set_font same",
    "set_font missing",
    "set_font_desc",
    "set_preview_text",
    "set_show_preview_entry",
    "set_level",
    "set_language",
    "set_filter_func",
    "prop font",
];

thread_local! {
    static MAP: FontMap = {
        let faces = FACES
            .iter()
            .map(|(file, family, face, weight, style)| {
                let bytes = std::fs::read(format!("{DEJAVU}/{file}")).unwrap();
                let font = Font::from_bytes(bytes.into()).unwrap();
                let description = TextFontDescription {
                    family: Some((*family).to_owned()),
                    weight: *weight,
                    style: *style,
                    ..TextFontDescription::default()
                };
                FontFace::new(Arc::new(font), description, face).unwrap()
            })
            .collect();
        FontMap::new(faces)
    };
}

/// The probe's font set as a HexTk font map (built once per test thread).
pub fn font_map() -> FontMap {
    MAP.with(FontMap::clone)
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

fn state(c: &FontChooser) -> String {
    let font = text(c.get_font());
    let family = c
        .font_family()
        .map_or("null".to_owned(), |family| family.name().to_owned());
    let face = c
        .font_face()
        .map_or("null".to_owned(), |face| face.name().to_owned());
    let map = if c.font_map().is_some() {
        "map"
    } else {
        "null"
    };
    format!(
        "font={font} desc={font} family={family} face={face} size={} level=0x{:x} preview={} \
         entry={} features=[{}] lang=[{}] map={map}",
        c.font_size(),
        level_bits(c.level()),
        c.preview_text(),
        c.show_preview_entry(),
        c.font_features(),
        text(c.get_language())
    )
}

fn level_bits(level: FontChooserLevel) -> u32 {
    [
        FontChooserLevel::STYLE,
        FontChooserLevel::SIZE,
        FontChooserLevel::VARIATIONS,
        FontChooserLevel::FEATURES,
    ]
    .iter()
    .zip([1, 2, 4, 8])
    .filter(|(flag, _)| level.contains(**flag))
    .map(|(_, bit)| bit)
    .sum()
}

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<&'static str>>>);

impl Log {
    fn watch(chooser: &FontChooser) -> Self {
        let log = Self::default();
        let sink = log.clone();
        chooser.connect_property_changed(move |property| {
            let name = match property {
                FontChooserProperty::Font => "font",
                FontChooserProperty::FontDescription => "font-desc",
                FontChooserProperty::FontFeatures => "font-features",
                FontChooserProperty::Language => "language",
                FontChooserProperty::Level => "level",
                FontChooserProperty::PreviewText => "preview-text",
                FontChooserProperty::ShowPreviewEntry => "show-preview-entry",
                FontChooserProperty::TweakAction => "tweak-action",
            };
            sink.0.borrow_mut().push(name);
        });
        log
    }

    fn take(&self) -> String {
        let names: Vec<&str> = self.0.borrow_mut().drain(..).collect();
        format!("[{}]", names.join(","))
    }
}

/// Runs a setter twice (the second an equal write) as the probe does for one member.
fn twice(c: &FontChooser, log: &Log, set: impl Fn(&FontChooser)) -> String {
    set(c);
    let first = format!("{} {}", state(c), log.take());
    set(c);
    format!("{first} {}", log.take())
}

fn member(c: &FontChooser, name: &str, log: &Log) -> String {
    match name {
        "defaults" => return state(c),
        "set_font serif" => drop(c.set_font("DejaVu Serif 14")),
        "set_font bold" => drop(c.set_font("DejaVu Sans Bold 9")),
        "set_font same" => {
            let _ = c.set_font("DejaVu Serif 14");
            log.take();
            let _ = c.set_font("DejaVu Serif 14");
        }
        "set_font missing" => drop(c.set_font("Nowhere Sans 12")),
        "set_font_desc" => {
            let value = TextFontDescriptionValue::from_string("DejaVu Sans Oblique 11").unwrap();
            let _ = c.set_font_description_value(Some(&value));
        }
        "set_preview_text" => return twice(c, log, |c| drop(c.set_preview_text("Hello"))),
        "set_show_preview_entry" => {
            return twice(c, log, |c| drop(c.set_show_preview_entry(false)));
        }
        "set_level" => return twice(c, log, |c| drop(c.set_level(FontChooserLevel::FAMILY))),
        "set_language" => return twice(c, log, |c| drop(c.set_language("de"))),
        "set_filter_func" => {
            let serif: FontFilter = Rc::new(|family, _| family.name() == "DejaVu Serif");
            let _ = c.set_filter_func(Some(serif));
            let first = log.take();
            let _ = c.set_font("DejaVu Sans 12");
            return format!("{first} {} {}", state(c), log.take());
        }
        "prop font" => drop(c.set_property(
            FontChooserProperty::Font,
            FontChooserValue::Text("DejaVu Serif 8".to_owned()),
        )),
        _ => unreachable!("unknown member {name}"),
    }
    format!("{} {}", state(c), log.take())
}

/// Terminal destroy: the destroyed chooser keeps its last font and the default settings and
/// refuses every write silently; GTK's disposed chooser loses its font and acts or crashes.
fn destroyed_row(name: &str) -> String {
    let base = "font=Sans 10 desc=Sans 10 family=Sans face=Regular size=10240 level=0x3 \
                preview=The quick brown fox jumps over the lazy dog. entry=true features=[] \
                lang=[und] map=null";
    match name {
        "defaults" => base.to_owned(),
        "set_preview_text" | "set_show_preview_entry" | "set_level" | "set_language" => {
            format!("{base} [] []")
        }
        "set_filter_func" => format!("[] {base} []"),
        _ => format!("{base} []"),
    }
}

/// pango_language_get_default follows the probe's LC_ALL=C ("c"); HexTk reads no locale and
/// starts undetermined ("und"): a host-configuration row.
fn host_language(row: &str) -> String {
    row.replace("lang=[c]", "lang=[und]")
}

/// A filter change re-selects through internal passes (GTK notifies font and font-desc twice);
/// the first notify list of the set_filter_func row is compared as the set of names.
fn filter_notifies_as_set(row: &str) -> String {
    let Some(rest) = row.strip_prefix('[') else {
        return row.to_owned();
    };
    let Some((list, tail)) = rest.split_once(']') else {
        return row.to_owned();
    };
    let mut names: Vec<&str> = list.split(',').filter(|name| !name.is_empty()).collect();
    names.sort_unstable();
    names.dedup();
    format!("[{}]{tail}", names.join(","))
}

fn chooser_rows(filter: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let stage = Stage::new(&scene);
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in MEMBERS.iter().copied().filter(|name| filter(name)) {
                let widget = FontChooserWidget::new(font_map()).unwrap();
                let placed = stage.place(&OwnedWidget::new(widget.clone()), phase);
                let log = Log::watch(&widget);
                let got = member(&widget, name, &log);
                drop(placed);
                let mut want = match phase {
                    Phase::Destroyed => destroyed_row(name),
                    _ => host_language(table.want(&format!("fc-{}|{name}", phase.label()))),
                };
                let mut got = got;
                if name == "set_filter_func" {
                    (got, want) = (filter_notifies_as_set(&got), filter_notifies_as_set(&want));
                }
                sweep.check(&format!("FontChooser::{name}"), phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn font_chooser_font_and_description_setters_select_and_notify_like_gtk_in_every_phase() {
    chooser_rows(
        |name| name == "defaults" || name.starts_with("set_font") || name == "prop font",
        "FontChooser fonts",
    );
}

#[test]
fn font_chooser_preview_level_language_and_filter_match_gtk_in_every_phase() {
    chooser_rows(
        |name| !(name == "defaults" || name.starts_with("set_font") || name == "prop font"),
        "FontChooser preview, level, language and filter",
    );
}

#[test]
fn font_chooser_font_activated_tweak_action_and_dialog_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("FontChooser signal, tweak action and dialog");
        let widget = FontChooserWidget::new(font_map()).unwrap();
        let placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
        let tweak = widget.get_tweak_action();
        let got = format!("tweak enabled={} state={}", tweak.enabled(), tweak.state());
        // GTK prints the action's name; HexTk's tweak action is the chooser's "tweak" action.
        sweep.check(
            "FontChooser",
            "tweak-action",
            got,
            table.want("tweak|action").to_owned(),
        );
        let chooser: FontChooser = (*widget).clone();
        let (connect, disconnect, trigger) = (chooser.clone(), chooser.clone(), chooser.clone());
        let case = SignalCase {
            widget: chooser.widget(),
            connect: Box::new(move |hook| Some(connect.connect_font_activated(move |_| hook()))),
            disconnect: Rc::new(move |id| disconnect.disconnect_font_activated(id)),
            trigger: Box::new(move || drop(trigger.font_activated("DejaVu Sans 12"))),
        };
        check_signal(&mut sweep, &table, "font-activated", &case);
        drop(placed);
        let dialog = FontChooserDialog::new(Some("Fonts"), None, font_map()).unwrap();
        let title = |dialog: &FontChooserDialog| {
            dialog
                .window()
                .title()
                .map_or("null".to_owned(), |title| title.to_string())
        };
        let got = format!("{} font={}", title(&dialog), text(dialog.get_font()));
        sweep.check(
            "FontChooserDialog",
            "new",
            got,
            table.want("fcd|new").to_owned(),
        );
        let _ = dialog.set_font("DejaVu Serif 14");
        let got = text(dialog.get_font());
        sweep.check(
            "FontChooserDialog",
            "set_font",
            got,
            table.want("fcd|set_font").to_owned(),
        );
        let untitled = FontChooserDialog::new(None, None, font_map()).unwrap();
        sweep.check(
            "FontChooserDialog",
            "null title",
            title(&untitled),
            table.want("fcd|null title").to_owned(),
        );
        dialog.window().widget().destroy();
        untitled.window().widget().destroy();
        sweep.finish();
    });
}

/// Re-probed by fin-gtk (V/probes/fin-gtk/fsd.c, fsd.out): an unshown GtkFontSelectionDialog
/// selects "DejaVu Sans Bold 20" (synthetic bold face); the k11 kit's row kept Sans 10.
const FSD_SET_FONT_NAME_ROW: &str = "1 DejaVu Sans Bold 20";

fn selection_state(s: &FontSelection) -> String {
    let family = s
        .family()
        .map_or("null".to_owned(), |family| family.name().to_owned());
    let face = s
        .face()
        .map_or("null".to_owned(), |face| face.name().to_owned());
    let size = s.size().unwrap_or(-1);
    format!(
        "name={} family={family} face={face} size={size} preview={}",
        s.font_name(),
        s.preview_text()
    )
}

/// The FontSelection rows: (phase, case) pairs whose value depends on GTK loading gtk-font-name
/// ("Sans 10") and the family lists only once the selection has a screen.
fn screen_dependent(phase: Phase, case: &str) -> bool {
    case == "defaults" || (phase == Phase::Unrealized && case != "parts")
}

fn font_selection_rows(include: fn(Phase, &str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in [Phase::Unrealized, Phase::Mapped, Phase::Hidden] {
            let selection = FontSelection::new(font_map()).unwrap();
            let placed = scene.place(&OwnedWidget::new(selection.clone()), phase);
            let mut row = |case: &str, got: String| {
                if include(phase, case) {
                    let want = table
                        .want(&format!("fs-{}|{case}", phase.label()))
                        .to_owned();
                    sweep.check(&format!("FontSelection::{case}"), phase.label(), got, want);
                }
            };
            row("defaults", selection_state(&selection));
            let kind =
                |widget: hex_toolkit::widget::WidgetState| widget.style_class().get_type_name();
            let parts = format!(
                "preview={} size={} families={} faces={} sizes={}",
                kind(selection.preview_entry().widget()),
                kind(selection.size_entry().widget()),
                kind(selection.family_list().unwrap().widget()),
                kind(selection.face_list().unwrap().widget()),
                kind(selection.size_list().unwrap().widget())
            );
            row("parts", parts);
            let result = u8::from(selection.set_font_name("DejaVu Serif 14").unwrap_or(false));
            row(
                "set_font_name serif",
                format!("{result} {}", selection_state(&selection)),
            );
            let result = u8::from(selection.set_font_name("Nowhere 9").unwrap_or(false));
            row(
                "set_font_name missing",
                format!("{result} {}", selection_state(&selection)),
            );
            let _ = selection.set_preview_text("Quick");
            row("set_preview_text", selection_state(&selection));
            let name = match selection.property("font-name") {
                Ok(FontChooserValue::Text(name)) => name,
                _ => "null".to_owned(),
            };
            let preview = match selection.property("preview-text") {
                Ok(FontChooserValue::Text(text)) => text,
                _ => "null".to_owned(),
            };
            row("props", format!("{name} {preview}"));
            drop(placed);
        }
        let dialog = FontSelectionDialog::new(Some("Pick font"), font_map()).unwrap();
        let mut row = |case: &str, got: String| {
            if include(Phase::Unrealized, case) {
                let want = if case == "set_font_name" {
                    FSD_SET_FONT_NAME_ROW.to_owned()
                } else {
                    table.want(&format!("fsd|{case}")).to_owned()
                };
                sweep.check("FontSelectionDialog", case, got, want);
            }
        };
        let title = dialog
            .window()
            .title()
            .map_or("null".to_owned(), |title| title.to_string());
        row(
            "new",
            format!(
                "{title} name={} preview={}",
                dialog.font_name(),
                dialog.preview_text()
            ),
        );
        let buttons = format!(
            "ok={} cancel={} selection={}",
            dialog.ok_button().label(),
            dialog.cancel_button().label(),
            dialog
                .font_selection()
                .widget()
                .style_class()
                .get_type_name()
        );
        let result = u8::from(dialog.set_font_name("DejaVu Sans Bold 20").unwrap_or(false));
        row("set_font_name", format!("{result} {}", dialog.font_name()));
        let _ = dialog.set_preview_text("Dialog text");
        row("set_preview_text", dialog.preview_text());
        if include(Phase::Mapped, "parts") {
            sweep.check(
                "FontSelectionDialog",
                "buttons",
                buttons,
                table.want("fsd|buttons").to_owned(),
            );
        }
        dialog.window().widget().destroy();
        sweep.finish();
    });
}

#[test]
fn font_selection_parts_font_names_and_preview_match_gtk_once_on_screen() {
    font_selection_rows(
        |phase, case| !screen_dependent(phase, case) && case != "new" && case != "set_font_name",
        "FontSelection on screen",
    );
}

#[test]
fn font_selection_default_font_and_unrealized_rows_match_gtk() {
    font_selection_rows(
        |phase, case| screen_dependent(phase, case) || case == "new" || case == "set_font_name",
        "FontSelection defaults before a screen",
    );
}
