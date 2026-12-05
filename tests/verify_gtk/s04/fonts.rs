//! Module: hex_toolkit.tests.verify_gtk.s04.fonts
//! Purpose: Check font choosers against GTK 3.24 with the fixture font only: set_font_map with a
//! new map, the same map and none in every phase; tweak-action notifies; GtkFontSelection
//! defaults, independence, font-name and preview-text writes in every phase; and
//! GtkFontSelectionDialog with get/set_font_name edges in every phase.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/fonts4.out (V/probes/gtk3-s04/fonts4.c):
//! group|state|step|value; the probe's fontconfig holds DejaVu Sans only, as fixture_font_map.
//! The property writes go through each class's generic set_property (GObject's g_object_set).

use crate::fixture::{fixture_font_map, on_scenario_stack};
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::font_chooser::{
    FontChooser, FontChooserLevel, FontChooserProperty, FontChooserValue, FontChooserWidget,
    FontSelection, FontSelectionDialog,
};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/fonts4.out");
/// GTK 3.24's gtk_font_selection_get_preview_text of a disposed selection reads its destroyed
/// entry (printed "(null)"); HexTk's destroyed selection keeps its last text (terminal destroy).
const DESTROYED_PREVIEW: [(&str, &str); 2] = [
    (
        "preview|destroyed|set_preview_text",
        "abcdefghijk ABCDEFGHIJK []",
    ),
    (
        "preview|destroyed|preview-text write",
        "abcdefghijk ABCDEFGHIJK []",
    ),
];
/// GTK's disposed selection takes the font-name and preview-text property writes and notifies;
/// HexTk's destroyed selection refuses them silently (terminal destroy).
const DESTROYED_SILENT: [&str; 2] = [
    "fontname|destroyed|font-name write same",
    "preview|destroyed|preview-text write same",
];
/// GTK's disposed selection has no face and names Sans 10, as HexTk's; GTK notifies the write,
/// HexTk's destroyed selection refuses it silently (terminal destroy).
const DESTROYED_NAMES: [(&str, &str); 2] = [
    ("fontname|destroyed|set_font_name", "0 Sans 10 []"),
    ("fontname|destroyed|font-name write", "Sans 10 []"),
];

/// GTK reloads its lists and notifies font, font-desc once per pass (three passes per map);
/// the count is not documented, so rows compare notified-or-not (k07 lesson).
fn emitted(list: &str) -> &'static str {
    if list == "[]" { "[]" } else { "notified" }
}

fn emitted_want(want: &str) -> String {
    match want.rsplit_once(' ') {
        Some((head, list)) if list.starts_with('[') => format!("{head} {}", emitted(list)),
        _ if want.starts_with('[') => emitted(want).to_owned(),
        _ => want.to_owned(),
    }
}

/// GTK's disposed chooser stores the map; HexTk's destroyed chooser refuses it (terminal
/// destroy), so it keeps none.
const DESTROYED_MAP: [(&str, &str); 2] = [
    ("fontmap|destroyed|set new map", "null []"),
    ("fontmap|destroyed|set same map", "null []"),
];

fn watch(chooser: &FontChooser) -> Log {
    let log = Log::default();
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
        sink.push(name);
    });
    log
}

#[test]
fn font_chooser_set_font_map_takes_new_same_and_no_maps_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("font chooser set_font_map");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for phase in Phase::ALL {
            let state = phase.label();
            let w = FontChooserWidget::new(fixture_font_map()).unwrap();
            let _placed = scene.place(&OwnedWidget::new(w.clone()), phase);
            let log = watch(&w);
            let map = fixture_font_map();
            let identity = |chooser: &FontChooser| match chooser.font_map() {
                Some(got) if got.same_map(&map) => "same",
                Some(_) => "other",
                None => "null",
            };
            let check = |rows: &mut Rows, step: &str, got: String| {
                let key = format!("fontmap|{state}|{step}");
                match DESTROYED_MAP.iter().find(|(name, _)| *name == key) {
                    Some((_, kept)) => rows.check_named("fontmap", state, step, &got, kept),
                    None => {
                        let want = emitted_want(rows.table.want(&key));
                        rows.sweep.check(&key, "emitted", got, want);
                    }
                }
            };
            let _ = w.set_font_map(Some(map.clone()));
            let got = format!("{} {}", identity(&w), emitted(&log.take()));
            check(&mut rows, "set new map", got);
            let _ = w.set_font_map(Some(map.clone()));
            let got = format!("{} {}", identity(&w), emitted(&log.take()));
            check(&mut rows, "set same map", got);
            let _ = w.set_font_map(None);
            let shown = if w.font_map().is_some() {
                "map"
            } else {
                "null"
            };
            check(
                &mut rows,
                "set null",
                format!("{shown} {}", emitted(&log.take())),
            );
            let _ = w.set_font_map(None);
            check(&mut rows, "set null again", emitted(&log.take()).to_owned());
            let action = w.get_tweak_action();
            if phase == Phase::Destroyed {
                rows.check("tweak", state, "tweak-action read", "object");
                continue;
            }
            let _ = w.set_level(FontChooserLevel::FAMILY);
            let _ = w.set_font("Sans Bold 20");
            let _ = action.change_state(true);
            let _ = action.change_state(false);
            let notified = if log.take().contains("tweak-action") {
                "yes"
            } else {
                "no"
            };
            let got = format!("{notified} action:object");
            rows.check("tweak", state, "tweak-action notified", got);
        }
        sweep.finish();
    });
}

fn selection_value(selection: &FontSelection) -> String {
    format!(
        "font:{} preview:{}",
        selection.font_name(),
        selection.preview_text()
    )
}

#[test]
fn font_selection_starts_at_gtk_defaults_independently_and_takes_edge_writes() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("font selection constructor");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let a = FontSelection::new(fixture_font_map()).unwrap();
        let size = a.size().map_or(-1, |size| size);
        let got = format!("{} size:{size}", selection_value(&a));
        rows.check("selection", "fresh", "defaults", got);
        let bogus = u8::from(a.set_font_name("Bogus Family 99").unwrap_or(false));
        let empty = u8::from(a.set_font_name("").unwrap_or(false));
        let _ = a.set_preview_text("");
        let got = format!(
            "bogus:{bogus} empty:{empty} font:{} preview:'{}'",
            a.font_name(),
            a.preview_text()
        );
        rows.check("selection", "fresh", "edge writes", got);
        let b = FontSelection::new(fixture_font_map()).unwrap();
        rows.check("selection", "fresh", "independent", selection_value(&b));
        sweep.finish();
    });
}

#[test]
fn font_selection_font_name_and_preview_text_follow_screen_phases_like_gtk() {
    font_selection_property_rows(&[Phase::Mapped, Phase::Hidden, Phase::Destroyed]);
}

#[test]
fn font_selection_font_name_and_preview_text_follow_the_unrealized_phase_like_gtk() {
    font_selection_property_rows(&[Phase::Unrealized]);
}

fn font_selection_property_rows(phases: &'static [Phase]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("font selection properties");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for &phase in phases {
            let state = phase.label();
            let s = FontSelection::new(fixture_font_map()).unwrap();
            let _placed = scene.place(&OwnedWidget::new(s.clone()), phase);
            let notes = Notes::watch(&s.widget());
            let check = |rows: &mut Rows, group: &str, step: &str, got: String| {
                let key = format!("{group}|{state}|{step}");
                let named = DESTROYED_PREVIEW.iter().chain(&DESTROYED_NAMES);
                if let Some((_, kept)) = named.clone().find(|(name, _)| *name == key) {
                    rows.check_named(group, state, step, &got, kept);
                } else if DESTROYED_SILENT.contains(&key.as_str()) {
                    rows.check_named(group, state, step, &got, "[]");
                } else {
                    rows.check(group, state, step, got);
                }
            };
            let ok = u8::from(s.set_font_name("Sans 20").unwrap_or(false));
            let got = format!("{ok} {} {}", s.font_name(), notes.take());
            check(&mut rows, "fontname", "set_font_name", got);
            let _ = s.set_font_name("Sans 20");
            check(&mut rows, "fontname", "set_font_name same", notes.take());
            let text = |value: &str| FontChooserValue::Text(value.to_owned());
            let _ = s.set_property("font-name", text("Sans 9"));
            let got = format!("{} {}", s.font_name(), notes.take());
            check(&mut rows, "fontname", "font-name write", got);
            let _ = s.set_property("font-name", text("Sans 9"));
            check(&mut rows, "fontname", "font-name write same", notes.take());
            let _ = s.set_preview_text("abc");
            let got = format!("{} {}", s.preview_text(), notes.take());
            check(&mut rows, "preview", "set_preview_text", got);
            let _ = s.set_preview_text("abc");
            check(&mut rows, "preview", "set_preview_text same", notes.take());
            let _ = s.set_property("preview-text", text("xyz"));
            let got = format!("{} {}", s.preview_text(), notes.take());
            check(&mut rows, "preview", "preview-text write", got);
            let _ = s.set_property("preview-text", text("xyz"));
            check(
                &mut rows,
                "preview",
                "preview-text write same",
                notes.take(),
            );
        }
        sweep.finish();
    });
}

#[test]
fn font_selection_dialog_names_fonts_through_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("font selection dialog");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        // FontSelectionDialog::new has no display environment, so it is never shown: the live
        // state is the unrealized dialog (GTK's mapped and hidden rows equal its rows).
        for phase in [Phase::Unrealized, Phase::Destroyed] {
            let state = phase.label();
            let d = FontSelectionDialog::new(Some("Fonts"), fixture_font_map()).unwrap();
            let window = d.window().widget();
            if phase == Phase::Destroyed {
                window.destroy();
            }
            let title = d
                .window()
                .title()
                .map_or("null".to_owned(), |t| t.to_string());
            let got = format!("font:{} selection:widget title:{title}", d.font_name());
            rows.check("fsdialog", state, "new", got);
            for (step, name) in [
                ("set_font_name", "Sans 14"),
                ("set_font_name unknown family", "Nonexistent Family 3"),
                ("set_font_name empty", ""),
            ] {
                let ok = u8::from(d.set_font_name(name).unwrap_or(false));
                rows.check("fsdialog", state, step, format!("{ok} {}", d.font_name()));
            }
            if phase != Phase::Destroyed {
                window.destroy();
            }
        }
        sweep.finish();
    });
}
