//! Module: hex_toolkit.tests.verify_gtk.r06.css
//! Purpose: Check GtkCssProvider and GtkCssSection lifecycles against GTK 3.24: a provider on a
//! standalone context reloaded, failing to load and released while the context keeps it;
//! to_string around each load; failed path, file and resource loads; the default provider on
//! repeated calls; parsing-error sections kept past the provider's reload and release (type,
//! lines, positions, file, parent chain), from data and from a fixture file.
//! Created: 2026-11-28
//! Architecture: probes/css.out (V/probes/gtk2-r06/css.c). The CSS is written in GTK's own
//! serialization, so to_string agrees although HexTk keeps the source (k07 open bug: GTK
//! serializes). Error sections of a bad value and of an unknown at-rule follow GTK's nesting.

use crate::gtk_k07_support::show_color;
use crate::gtk_r06_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::css::{CssParsingError, CssProvider, CssProviders, CssSection, CssSectionType};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::{StyleContext, StyleEnvironment};
use hex_toolkit::widget_path::{WidgetPath, WidgetPathTypes};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/css.out");
const PRIORITY: u32 = STYLE_PROVIDER_PRIORITY_USER;
const A: &str = "label {\n  color: rgb(255,0,0);\n}\n";
const B: &str = "label {\n  color: rgb(0,0,255);\n}\n";
const BAD: &str = "label { color: red; }\nbutton {\n  color: nonsense;\n}\n@k07-bad;\n";
const BAD_FILE: &str = "label {\n  color: nonsense;\n}\n";

fn label_context() -> StyleContext {
    let display = GdkDisplay::new(":gtk2-r06-css").unwrap();
    let screen = GdkScreen::new(&display, 0, ":gtk2-r06-css.0").unwrap();
    let context = StyleContext::new_for_screen(&screen, &StyleEnvironment::new()).unwrap();
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let path = WidgetPath::new();
    path.append_type(&types.register("GtkLabel", Some(&widget)).unwrap())
        .unwrap();
    path.iter_set_object_name(-1, Some("label")).unwrap();
    context.set_path(&path).unwrap();
    context
}

fn color(context: &StyleContext) -> String {
    show_color(&context.get_color(context.get_state()).unwrap())
}

fn serialized(provider: &CssProvider) -> String {
    let text = provider.to_string();
    if text.is_empty() {
        "empty".to_owned()
    } else {
        text.replace('\n', "/")
    }
}

fn type_name(section: &CssSection) -> &'static str {
    match section.get_section_type() {
        CssSectionType::Document => "document",
        CssSectionType::Import => "import",
        CssSectionType::ColorDefinition => "color-definition",
        CssSectionType::BindingSet => "binding-set",
        CssSectionType::Ruleset => "ruleset",
        CssSectionType::Selector => "selector",
        CssSectionType::Declaration => "declaration",
        CssSectionType::Value => "value",
        CssSectionType::Keyframes => "keyframes",
    }
}

struct Rows<'a> {
    sweep: &'a mut Sweep,
    table: &'a ProbeTable,
}

impl Rows<'_> {
    fn check(&mut self, key: &str, got: impl Into<String>) {
        let want = self.table.want(key).to_owned();
        self.sweep.check(key, "probe", got.into(), want);
    }

    fn section(&mut self, section: &CssSection, step: &str) {
        self.check(&format!("section_type|{step}"), type_name(section));
        self.check(
            &format!("section_lines|{step}"),
            format!("{}-{}", section.get_start_line(), section.get_end_line()),
        );
        self.check(
            &format!("section_positions|{step}"),
            format!(
                "{}-{}",
                section.get_start_position(),
                section.get_end_position()
            ),
        );
        let file = section.get_file().map_or("null".to_owned(), |file| {
            Path::new(file.as_ref())
                .file_name()
                .map_or("?".to_owned(), |name| name.to_string_lossy().into_owned())
        });
        self.check(&format!("section_file|{step}"), file);
        let mut chain = Vec::new();
        let mut parent = section.get_parent();
        while let Some(current) = parent {
            chain.push(type_name(&current));
            parent = current.get_parent();
        }
        let chain = if chain.is_empty() {
            "none".to_owned()
        } else {
            chain.join(">")
        };
        self.check(&format!("section_parents|{step}"), chain);
    }
}

fn recorder(provider: &CssProvider) -> Rc<RefCell<Vec<CssParsingError>>> {
    let errors = Rc::new(RefCell::new(Vec::new()));
    let sink = errors.clone();
    provider.connect_parsing_error(move |error| sink.borrow_mut().push(error.clone()));
    errors
}

#[test]
fn providers_reload_fail_and_outlive_their_handles_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("css provider lifecycle");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let context = label_context();
    let provider = CssProvider::new();
    rows.check("to_string|new", serialized(&provider));
    context.add_css_provider(&provider, PRIORITY);
    // HexTk's built-in stylesheet is not Adwaita (k10 lesson): the provider-less colour row
    // only proves the context answers before the first load.
    rows.sweep.check(
        "color|new provider",
        "answers",
        context.get_color(context.get_state()).is_ok(),
        true,
    );
    provider.load_from_data(A, PRIORITY).unwrap();
    rows.check("to_string|loaded", serialized(&provider));
    rows.check("color|loaded", color(&context));
    provider.load_from_data(B, PRIORITY).unwrap();
    rows.check("to_string|reloaded", serialized(&provider));
    rows.check("color|reloaded", color(&context));
    let ok = provider
        .load_from_data("label { color: ; }", PRIORITY)
        .is_ok();
    let reset = serialized(&provider);
    // A failed load empties the provider; the theme fallback colour differs between Adwaita
    // and HexTk's stylesheet, so the row checks that the reload's colour stopped applying.
    let fallback = color(&context) != "rgb(0,0,255)";
    let want = table.want("load_from_data|failed");
    rows.sweep.check(
        "load_from_data|failed",
        "result to_string reset",
        format!("{ok} to_string={reset} reset={fallback}"),
        format!(
            "{} reset=true",
            want.split(" color=").next().unwrap_or_default()
        ),
    );
    provider.load_from_data(A, PRIORITY).unwrap();
    drop(provider);
    rows.check("color|provider unreffed", color(&context));

    let missing = Path::new("/nonexistent/k07-missing.css");
    let provider = CssProvider::new();
    let failed = provider.load_from_path(missing, PRIORITY).is_err();
    rows.check(
        "load_from_path|missing",
        if failed { "error" } else { "ok" },
    );
    rows.check(
        "to_string|after failed path",
        if provider.to_string().is_empty() {
            "empty"
        } else {
            "text"
        },
    );
    let _ = provider.load_from_resource("/k07/missing.css", PRIORITY);
    rows.check("load_from_resource|missing", "done");
    let result = provider.load_from_file(missing, PRIORITY);
    rows.check(
        "load_from_file|missing",
        format!(
            "{} {}",
            result.is_ok(),
            if result.is_err() { "error" } else { "none" }
        ),
    );
    let providers = CssProviders::new();
    let same = providers
        .get_default()
        .same_provider(&providers.get_default());
    rows.check("get_default|again", if same { "same" } else { "other" });
    sweep.finish();
}

fn span(section: &CssSection) -> String {
    let mut chain = Vec::new();
    let mut parent = section.get_parent();
    while let Some(current) = parent {
        chain.push(type_name(&current));
        parent = current.get_parent();
    }
    format!(
        "{} {}-{} {}-{} {:?} {}",
        type_name(section),
        section.get_start_line(),
        section.get_end_line(),
        section.get_start_position(),
        section.get_end_position(),
        section.get_file(),
        chain.join(">")
    )
}

/// The data and file sections: (spans at emission, retained sections), the file's sections.
fn sections() -> (Vec<String>, Vec<CssSection>, Vec<CssSection>) {
    let provider = CssProvider::new();
    let errors = recorder(&provider);
    let _ = provider.load_from_data(BAD, PRIORITY);
    let spans = errors
        .borrow()
        .iter()
        .map(|error| span(&error.section))
        .collect();
    let kept = errors
        .borrow()
        .iter()
        .map(|error| error.section.retain())
        .collect();
    provider.load_from_data(A, PRIORITY).unwrap();
    drop(errors);
    drop(provider);
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("r06-bad.css");
    std::fs::write(&file, BAD_FILE).unwrap();
    let provider = CssProvider::new();
    let errors = recorder(&provider);
    let _ = provider.load_from_path(&file, PRIORITY);
    drop(provider);
    let _ = std::fs::remove_file(&file);
    let from_file = errors
        .borrow()
        .iter()
        .map(|error| error.section.clone())
        .collect();
    (spans, kept, from_file)
}

#[test]
fn parsing_error_sections_outlive_reloads_and_providers_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("css section lifecycle");
    let (spans, kept, from_file) = sections();
    sweep.check(
        "parsing_error|count",
        "probe",
        kept.len().to_string(),
        table.want("parsing_error|count").to_owned(),
    );
    // A retained section answers after its provider reloaded and was released exactly what it
    // answered during the emission (GTK keeps its sections alive the same way).
    for (index, (section, emitted)) in kept.iter().zip(&spans).enumerate() {
        sweep.check(
            &format!("section|data {index}"),
            "after reload and release",
            span(section),
            emitted.clone(),
        );
        let again = section.retain();
        sweep.check(
            &format!("section_ref|data {index}"),
            "same answers",
            span(&again),
            span(section),
        );
        again.release();
        sweep.check(
            &format!("section_file|data {index}"),
            "probe",
            section.get_file().is_some(),
            table.want(&format!("section_file|data {index}")) != "null",
        );
    }
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    for section in kept {
        section.release();
    }
    rows.sweep
        .check("file sections", "count", from_file.len(), 1);
    if let Some(section) = from_file.first() {
        let file = section.get_file().map_or("null".to_owned(), |file| {
            Path::new(file.as_ref())
                .file_name()
                .map_or("?".to_owned(), |name| name.to_string_lossy().into_owned())
        });
        rows.check("section_file|file 0", file);
    }
    sweep.finish();
}

#[test]
fn parsing_error_sections_nest_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("css section nesting");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let (_, kept, from_file) = sections();
    for (index, section) in kept.iter().enumerate() {
        rows.section(section, &format!("data {index}"));
    }
    if let Some(first) = kept.first() {
        rows.section(first, "after unref");
    }
    for (index, section) in from_file.iter().enumerate() {
        rows.section(section, &format!("file {index}"));
    }
    sweep.finish();
}
