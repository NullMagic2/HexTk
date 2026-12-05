//! Module: hex_toolkit.tests.verify_gtk.s03.css
//! Purpose: Check GtkCssSection answers for edge inputs against GTK 3.24 (an error at EOF, after
//! multibyte text, on CRLF and tab lines, at byte 0, after a 300-column run, an unknown
//! property, a bad selector, a stray brace, a last line without newline, empty data) during the
//! parsing-error emission and after the load, with ref/unref pairs and the root's parent; the
//! named-theme cache across calls, a rewritten theme file and variants; and a provider class's
//! parsing_error handler across loads, signal handlers and a released context and provider.
//! Created: 2026-12-01
//! Architecture: probes/css3.out (V/probes/gtk3-s03/css3.c). Positions are byte columns, as GTK
//! reports them. Theme files live under CARGO_TARGET_TMPDIR; no system theme dir is searched.

use crate::gtk_k07_support::show_color;
use crate::gtk_s03_support::{KEY_FIELDS, Rows};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::css::{
    CssParsingError, CssProvider, CssProviderClass, CssProviders, CssSection, CssSectionType,
};
use hex_toolkit::settings::{STYLE_PROVIDER_PRIORITY_USER, SettingsDirectories};
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::widget_path::{WidgetPath, WidgetPathTypes};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/css3.out");
const PRIORITY: u32 = STYLE_PROVIDER_PRIORITY_USER;
const REF_PAIRS: usize = 100;
const THEME: &str = "S03Theme";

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

/// css3.c's span(): every section from this one to the root, "type sl:sp-el:ep" joined by '>'.
fn span(section: &CssSection) -> String {
    let mut parts = Vec::new();
    let mut current = Some(section.clone());
    while let Some(section) = current {
        parts.push(format!(
            "{} {}:{}-{}:{}",
            type_name(&section),
            section.get_start_line(),
            section.get_start_position(),
            section.get_end_line(),
            section.get_end_position()
        ));
        current = section.get_parent();
    }
    parts.join(">")
}

fn wide() -> String {
    format!("{}label {{ color: nonsense; }}\n", " ".repeat(300))
}

fn cases() -> Vec<(&'static str, String)> {
    [
        ("eof value", "label { color: "),
        (
            "multibyte",
            "/* \u{e9}\u{e9}\u{e9} */ label { color: nonsense; }\n",
        ),
        ("crlf", "label {\r\n  color: nonsense;\r\n}\r\n"),
        ("tab", "label {\n\tcolor: nonsense;\n}\n"),
        ("first byte", "@k07-bad;\n"),
        ("long line", ""),
        ("unknown property", "label { k07-unknown: 1; }\n"),
        ("selector", "label!! { color: red; }\n"),
        ("stray brace", "}\n"),
        (
            "no final newline",
            "label { color: red; }\nbutton { color: nonsense; }",
        ),
        ("empty", ""),
    ]
    .into_iter()
    .map(|(name, data)| {
        let data = if name == "long line" {
            wide()
        } else {
            data.to_owned()
        };
        (name, data)
    })
    .collect()
}

#[test]
fn css_sections_answer_edge_inputs_live_and_kept_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("css section edge inputs");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    for (name, data) in cases() {
        let provider = CssProvider::new();
        let live = Rc::new(RefCell::new(Vec::new()));
        let sink = live.clone();
        provider.connect_parsing_error(move |error: &CssParsingError| {
            let mut live = sink.borrow_mut();
            let index = live.len();
            live.push((index, span(&error.section), error.section.retain()));
        });
        let _ = provider.load_from_data(&data, PRIORITY);
        drop(provider);
        let live = live.take();
        rows.check("errors", name, live.len().to_string());
        for (index, emitted, section) in live {
            rows.check("section", &format!("{name} {index} live"), emitted);
            rows.check("section", &format!("{name} {index} kept"), span(&section));
            let again = section.retain();
            for _ in 0..REF_PAIRS {
                again.retain().release();
            }
            rows.check(
                "ref",
                &format!("{name} {index}"),
                format!("same {}", span(&again)),
            );
            again.release();
            let mut root = section.clone();
            while let Some(parent) = root.get_parent() {
                root = parent;
            }
            rows.check(
                "root",
                &format!("{name} {index}"),
                format!(
                    "{} parent={}",
                    type_name(&root),
                    if root.get_parent().is_some() {
                        "section"
                    } else {
                        "null"
                    }
                ),
            );
            drop(root);
            section.release();
        }
    }
    sweep.finish();
}

fn theme_root() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("gtk3-s03-themes")
}

fn write_theme(file: &str, css: &str) {
    let directory = theme_root().join("data/themes").join(THEME).join("gtk-3.0");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join(file), css).unwrap();
}

fn label_context() -> StyleContext {
    let context = StyleContext::new_standalone().unwrap();
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let path = WidgetPath::new();
    path.append_type(&types.register("GtkLabel", Some(&widget)).unwrap())
        .unwrap();
    path.iter_set_object_name(-1, Some("label")).unwrap();
    context.set_path(&path).unwrap();
    context
}

fn color_with(provider: &CssProvider) -> String {
    let context = label_context();
    context.add_css_provider(provider, PRIORITY);
    context
        .get_color(context.get_state())
        .map_or("error".to_owned(), |c| show_color(&c))
}

fn same(left: &CssProvider, right: &CssProvider) -> &'static str {
    if left.same_provider(right) {
        "same"
    } else {
        "other"
    }
}

#[test]
fn named_theme_providers_stay_cached_across_rewrites_and_variants_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("named css providers");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let root = theme_root();
    let _ = std::fs::remove_dir_all(&root);
    write_theme("gtk.css", "label { color: #ff0000; }\n");
    write_theme("gtk-dark.css", "label { color: #0000ff; }\n");
    let directories = SettingsDirectories {
        home: root.join("home"),
        user_data: root.join("data"),
        user_config: root.join("config"),
        system_data: Vec::new(),
        system_config: Vec::new(),
        data_prefix: root.join("prefix"),
        sysconf: root.join("etc"),
    };
    let providers = CssProviders::with_locations(directories, None);
    let first = providers.get_named(THEME, None).unwrap();
    rows.check("get_named", "first", color_with(&first));
    let again = providers.get_named(THEME, None).unwrap();
    rows.check(
        "get_named",
        "again",
        format!("{} {}", same(&again, &first), color_with(&again)),
    );
    write_theme("gtk.css", "label { color: #00ff00; }\n");
    let again = providers.get_named(THEME, None).unwrap();
    rows.check(
        "get_named",
        "file rewritten",
        format!("{} {}", same(&again, &first), color_with(&again)),
    );
    let dark = providers.get_named(THEME, Some("dark")).unwrap();
    rows.check(
        "get_named",
        "variant",
        format!("{} {}", same(&dark, &first), color_with(&dark)),
    );
    let none = providers.get_named(THEME, Some("k07none")).unwrap();
    rows.check(
        "get_named",
        "missing variant",
        format!("{} {}", same(&none, &first), color_with(&none)),
    );
    let dark2 = providers.get_named(THEME, Some("dark")).unwrap();
    rows.check("get_named", "variant again", same(&dark2, &dark));
    let _ = first.load_from_data("label { color: #ffff00; }", PRIORITY);
    let again = providers.get_named(THEME, None).unwrap();
    rows.check(
        "get_named",
        "cached provider reloaded",
        format!("{} {}", same(&again, &first), color_with(&again)),
    );
    let _ = std::fs::remove_dir_all(&root);
    sweep.finish();
}

type Log = Rc<RefCell<Vec<&'static str>>>;

fn take(log: &Log) -> String {
    let names = log.borrow().join(",");
    log.borrow_mut().clear();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names
    }
}

/// css3.c's ProbeCss: logs the parsing_error class handler.
struct Logged(Log);

impl CssProviderClass for Logged {
    fn parsing_error(&self, _provider: &CssProvider, _error: &CssParsingError) {
        self.0.borrow_mut().push("class");
    }
}

#[test]
fn parsing_error_class_handler_follows_handlers_loads_and_release_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("parsing_error class handler");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let bad = "label { color: nonsense; }\n";
    let log: Log = Rc::default();
    let provider = CssProvider::with_class(Rc::new(Logged(log.clone())));
    let _ = provider.load_from_data(bad, PRIORITY);
    rows.check("parsing_error", "first load", take(&log));
    let sink = log.clone();
    let id = provider.connect_parsing_error(move |_| sink.borrow_mut().push("handler"));
    let _ = provider.load_from_data(bad, PRIORITY);
    rows.check("parsing_error", "with handler", take(&log));
    provider.disconnect_parsing_error(id);
    let _ = provider.load_from_data(
        "label { color: nonsense; }\nbutton { k07-x: 1; }\n",
        PRIORITY,
    );
    rows.check("parsing_error", "two errors", take(&log));
    let _ = provider.load_from_data("label { color: #ff0000; }\n", PRIORITY);
    rows.check("parsing_error", "valid data", take(&log));
    let context = label_context();
    context.add_css_provider(&provider, PRIORITY);
    let _ = provider.load_from_data(bad, PRIORITY);
    rows.check("parsing_error", "in a context", take(&log));
    drop(context);
    let _ = provider.load_from_data(bad, PRIORITY);
    rows.check("parsing_error", "context released", take(&log));
    drop(provider);
    rows.check("parsing_error", "provider released", take(&log));
    sweep.finish();
}
