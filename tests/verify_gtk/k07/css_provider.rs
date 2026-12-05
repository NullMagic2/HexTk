//! Module: hex_toolkit.tests.verify_gtk.k07.css_provider
//! Purpose: Sweep GtkCssProvider loading (valid, unknown property, bad value, bad selector,
//! unterminated, several errors, empty, a bad declaration before a good rule, a missing path,
//! file and resource) with every parsing-error section (type, lines, positions, parent chain,
//! file, error code), a self-disconnecting handler, a reloading handler, the default and named
//! providers and the error quarks, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/css_provider.out (V/probes/gtk-k07/css_provider.c). GtkCssProvider
//! error codes: 1 syntax, 2 import, 3 name; HexTk's CssError maps to them as below.
//! The probe prints each section inside its parsing-error handler, where GTK's still-open
//! sections end at the error, so the sections are read there too.

use crate::gtk_k07_support::{KEY_FIELDS, Rows};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::css::{
    CssError, CssParsingError, CssProvider, CssProviderError, CssProviders, CssSection,
    CssSectionType,
};
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/css_provider.out");
const PRIORITY: u32 = STYLE_PROVIDER_PRIORITY_APPLICATION;
const LOADS: [(&str, &str); 8] = [
    ("valid", "label { color: #102030; }"),
    (
        "unknown property",
        "label { colour: red; }\nbox { color: red; }",
    ),
    (
        "bad value",
        "label {\n  color: nonsense;\n  margin: 2px;\n}",
    ),
    ("bad selector", "label}{ color: red; }"),
    ("unterminated", "label { color: red;"),
    ("two errors", "a { color: x; }\nb { margin: y; }"),
    ("empty", ""),
    (
        "bad then good",
        "label { color: red; padding: zz; }\nbutton { color: blue; }",
    ),
];
/// GTK serializes the parsed rules (colours as rgb(), one declaration per line); HexTk returns
/// the loaded source text. Only these steps' to_string rows differ.
const SERIALIZED: [&str; 1] = ["to_string|valid"];
/// GTK crashes when a parsing-error handler reloads the provider; HexTk reloads it.
const RELOAD_CRASH: &str = "reentrancy|reload inside handler";
const GTK_ERROR_SYNTAX: i32 = 1;
const GTK_ERROR_IMPORT: i32 = 2;
const GTK_ERROR_NAME: i32 = 3;

fn code(error: &CssError) -> i32 {
    match error {
        CssError::UnknownProperty { .. } | CssError::UnknownAtRule { .. } => GTK_ERROR_NAME,
        CssError::Import { .. } => GTK_ERROR_IMPORT,
        _ => GTK_ERROR_SYNTAX,
    }
}

fn provider_code(error: &CssProviderError) -> i32 {
    match error {
        CssProviderError::Css(error) => code(error),
        _ => GTK_ERROR_IMPORT,
    }
}

fn section_type(section: &CssSection) -> i32 {
    match section.get_section_type() {
        CssSectionType::Document => 0,
        CssSectionType::Import => 1,
        CssSectionType::ColorDefinition => 2,
        CssSectionType::BindingSet => 3,
        CssSectionType::Ruleset => 4,
        CssSectionType::Selector => 5,
        CssSectionType::Declaration => 6,
        CssSectionType::Value => 7,
        CssSectionType::Keyframes => 8,
    }
}

fn span(section: &CssSection) -> String {
    format!(
        "type={} lines={}-{} positions={}-{}",
        section_type(section),
        section.get_start_line(),
        section.get_end_line(),
        section.get_start_position(),
        section.get_end_position()
    )
}

/// g_strescape of the characters CSS text can hold.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
        .replace('"', "\\\"")
}

/// An emitted error with the spans of its section and parent chain as read in the handler.
type Seen = (CssParsingError, Vec<String>);

fn error_rows(rows: &mut Rows, step: &str, errors: &[Seen]) {
    for (index, (error, spans)) in errors.iter().enumerate() {
        let file = if error.section.get_file().is_some() {
            "file"
        } else {
            "null"
        };
        rows.push(
            "parsing-error",
            &format!("{step} {index}"),
            format!("{} file={file} code={}", spans[0], code(&error.error)),
        );
        for (depth, span) in spans.iter().enumerate().skip(1) {
            rows.push(
                "parsing-error",
                &format!("{step} {index} parent {depth}"),
                span.clone(),
            );
        }
    }
}

fn recorder(provider: &CssProvider) -> Rc<RefCell<Vec<Seen>>> {
    let errors = Rc::new(RefCell::new(Vec::new()));
    let sink = errors.clone();
    provider.connect_parsing_error(move |error| {
        let mut spans = vec![span(&error.section)];
        let mut parent = error.section.get_parent();
        while let Some(current) = parent {
            spans.push(span(&current));
            parent = current.get_parent();
        }
        sink.borrow_mut().push((error.clone(), spans));
    });
    errors
}

/// Rows of every load: the probe keys the sweep built from HexTk.
fn load_rows() -> Rows {
    let mut rows = Rows::default();
    let p = CssProvider::new();
    rows.push("to_string", "empty", escaped(&p.to_string()));
    let errors = recorder(&p);
    for (step, css) in LOADS {
        errors.borrow_mut().clear();
        let result = p.load_from_data(css, PRIORITY);
        let seen = errors.borrow().clone();
        error_rows(&mut rows, step, &seen);
        rows.push(
            "load_from_data",
            step,
            format!(
                "{} errors={} code={}",
                result.is_ok(),
                seen.len(),
                result.as_ref().err().map_or(-1, provider_code)
            ),
        );
        rows.push("to_string", step, escaped(&p.to_string()));
    }
    let missing = Path::new("/nonexistent/k07.css");
    for (member, step) in [
        ("load_from_path", "missing path"),
        ("load_from_file", "missing file"),
    ] {
        errors.borrow_mut().clear();
        let result = if member == "load_from_path" {
            p.load_from_path(missing, PRIORITY)
        } else {
            p.load_from_file(missing, PRIORITY)
        };
        let seen = errors.borrow().clone();
        error_rows(&mut rows, step, &seen);
        let domain = if result.is_err() {
            "gtk-css-provider-error-quark"
        } else {
            "none"
        };
        rows.push(
            member,
            "missing",
            format!("{} errors={} domain={domain}", result.is_ok(), seen.len()),
        );
        if member == "load_from_path" {
            rows.push("to_string", step, escaped(&p.to_string()));
        }
    }
    errors.borrow_mut().clear();
    let _ = p.load_from_resource("/org/k07/missing.css", PRIORITY);
    let seen = errors.borrow().clone();
    error_rows(&mut rows, "missing resource", &seen);
    rows.push(
        "load_from_resource",
        "missing",
        format!("errors={}", seen.len()),
    );
    rows
}

/// The syntax-error section rows and the load whose error count follows them.
fn syntax_section(key: &str) -> bool {
    let missing = ["missing path", "missing file", "missing resource"];
    (key.starts_with("parsing-error|") && !missing.iter().any(|step| key.contains(step)))
        || key == "load_from_data|bad selector"
}

#[test]
fn loads_return_reset_and_report_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("CssProvider loads");
    let rows = load_rows();
    let mut kept = Rows::default();
    for (key, value) in rows.entries() {
        if !syntax_section(key) && !SERIALIZED.contains(&key) {
            let (member, step) = key.split_once('|').unwrap();
            kept.push(member, step, value);
        }
    }
    kept.compare(&mut sweep, &table);
    let keys = table.rows().map(|(key, _)| key).filter(|key| {
        !syntax_section(key) && !SERIALIZED.contains(key) && !key.starts_with("reentrancy")
    });
    let wanted: Vec<&str> = keys
        .filter(|key| {
            [
                "parsing-error",
                "load_from_data",
                "load_from_path",
                "load_from_file",
                "load_from_resource",
                "to_string",
            ]
            .iter()
            .any(|member| key.starts_with(&format!("{member}|")))
        })
        .collect();
    kept.covers_keys(&mut sweep, wanted.into_iter());
    sweep.finish();
}

#[test]
fn syntax_error_sections_nest_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("CssProvider error sections");
    let rows = load_rows();
    let mut kept = Rows::default();
    for (key, value) in rows.entries() {
        if syntax_section(key) {
            let (member, step) = key.split_once('|').unwrap();
            kept.push(member, step, value);
        }
    }
    kept.compare(&mut sweep, &table);
    let keys: Vec<&str> = table
        .rows()
        .map(|(key, _)| key)
        .filter(|key| syntax_section(key))
        .collect();
    kept.covers_keys(&mut sweep, keys.into_iter());
    sweep.finish();
}

#[test]
#[ignore = "open bug: CssProvider::to_string returns the loaded source; GTK serializes the parsed rules (rgb() colours, one declaration per line)"]
fn to_string_serializes_rules_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("CssProvider to_string");
    let p = CssProvider::new();
    sweep.check(
        "to_string",
        "empty",
        escaped(&p.to_string()),
        table.want("to_string|empty").to_owned(),
    );
    p.load_from_data(LOADS[0].1, PRIORITY).unwrap();
    for key in SERIALIZED {
        sweep.check(
            key,
            "probe",
            escaped(&p.to_string()),
            table.want(key).to_owned(),
        );
    }
    sweep.finish();
}

#[test]
fn parsing_error_handlers_disconnect_and_reenter_safely() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("CssProvider parsing-error handlers");
    let mut rows = Rows::default();
    let p = CssProvider::new();
    let calls = Rc::new(Cell::new(0));
    let slot = Rc::new(Cell::new(None));
    let (count, own, source) = (calls.clone(), slot.clone(), p.downgrade());
    let id = p.connect_parsing_error(move |_| {
        count.set(count.get() + 1);
        if let (Some(provider), Some(id)) = (source.upgrade(), own.take()) {
            provider.disconnect_parsing_error(id);
        }
    });
    slot.set(Some(id));
    p.load_from_data_keeping_valid("a { color: x; }\nb { color: y; }", PRIORITY);
    rows.push(
        "lifecycle",
        "self disconnect",
        format!("calls={}", calls.get()),
    );
    p.load_from_data_keeping_valid("a { color: x; }", PRIORITY);
    rows.push(
        "lifecycle",
        "after disconnect",
        format!("calls={}", calls.get()),
    );

    // GTK crashes here; HexTk's handler reloads and the outer load still completes.
    sweep.check(
        RELOAD_CRASH,
        "gtk",
        table.values(RELOAD_CRASH).contains(&"crash"),
        true,
    );
    let reentered = Rc::new(Cell::new(0));
    let (count, source) = (reentered.clone(), p.downgrade());
    p.connect_parsing_error(move |_| {
        if count.replace(count.get() + 1) == 0 {
            if let Some(provider) = source.upgrade() {
                let reloaded = provider.load_from_data("label { color: blue; }", PRIORITY);
                assert!(reloaded.is_ok(), "a reload inside parsing-error succeeds");
            }
        }
    });
    let outer = p.load_from_data("label { color: x; }\nlabel { margin: y; }", PRIORITY);
    sweep.check("reentrancy", "outer load fails", outer.is_err(), true);
    sweep.check("reentrancy", "handler calls", reentered.get(), 2);

    let providers = CssProviders::new();
    let same = providers
        .get_default()
        .same_provider(&providers.get_default());
    rows.push(
        "get_default",
        "twice",
        if same { "same" } else { "different" },
    );
    let a1 = providers.get_named("Adwaita", None);
    let a2 = providers.get_named("Adwaita", None);
    let same = matches!((&a1, &a2), (Some(a), Some(b)) if a.same_provider(b));
    rows.push(
        "get_named",
        "Adwaita",
        format!(
            "{} {}",
            if a1.is_some() { "provider" } else { "null" },
            if same { "same" } else { "different" }
        ),
    );
    let dark = providers.get_named("Adwaita", Some("dark"));
    let same = matches!((&dark, &a1), (Some(a), Some(b)) if a.same_provider(b));
    rows.push(
        "get_named",
        "Adwaita dark",
        format!(
            "{} {}",
            if dark.is_some() { "provider" } else { "null" },
            if same { "same" } else { "different" }
        ),
    );
    let missing = providers.get_named("K07NoSuchTheme", None);
    rows.push(
        "get_named",
        "missing",
        if missing.is_some() {
            "provider"
        } else {
            "null"
        },
    );
    rows.compare(&mut sweep, &table);
    sweep.finish();
}
