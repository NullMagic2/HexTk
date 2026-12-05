//! Module: hex_toolkit.tests.verify_gtk.r07.printop
//! Purpose: Sweep GtkPrintOperation's getters and its boolean and custom tab label setters in
//! the operation's edge states against GTK 3.24: fresh, inside draw-page of an export, after a
//! successful export, after an export to an unwritable path and after a cancel before the run,
//! with repeated, empty and NULL values and the notify names each write emits.
//! Created: 2026-11-28
//! Architecture: probes/printop.out (V/probes/gtk2-r07/printop.c). Exports write only into the
//! runner's scratch directory; no printer, print dialog or previewer is involved. Each state
//! gets a fresh PrintOperation::new with one page; runs use run() on an explicit main loop.

use crate::gtk_k12_support::{Log, flag, scratch_dir, status_number};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::printing::{PrintAction, PrintOperation, PrintPropertyValue};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/printop.out");
const KEY_FIELDS: usize = 2;
const BOOLEAN_SETTERS: [(&str, &str); 3] = [
    ("set_embed_page_setup", "embed-page-setup"),
    ("set_show_progress", "show-progress"),
    ("set_track_print_status", "track-print-status"),
];
const BOOLEAN_CASES: [(&str, bool); 4] = [
    ("true", true),
    ("true again", true),
    ("false", false),
    ("false again", false),
];
const LABEL_CASES: [(&str, Option<&str>); 5] = [
    ("mnemonic", Some("_Tab")),
    ("same", Some("_Tab")),
    ("empty", Some("")),
    ("null", None),
    ("null again", None),
];

type Rows = Rc<RefCell<Vec<(String, String)>>>;

fn property_text(operation: &PrintOperation, name: &str) -> String {
    match operation.property(name).expect("known property") {
        PrintPropertyValue::Bool(value) => value.to_string(),
        PrintPropertyValue::Text(value) => value.unwrap_or_else(|| "null".to_owned()),
        _ => "other".to_owned(),
    }
}

fn getters(operation: &PrintOperation, state: &str, rows: &Rows) {
    let present = |set: bool| if set { "set" } else { "null" }.to_owned();
    let values = [
        (
            "get_default_page_setup",
            present(operation.get_default_page_setup().is_some()),
        ),
        (
            "get_print_settings",
            present(operation.get_print_settings().is_some()),
        ),
        (
            "get_embed_page_setup",
            flag(operation.get_embed_page_setup()),
        ),
        ("get_has_selection", flag(operation.get_has_selection())),
        (
            "get_support_selection",
            flag(operation.get_support_selection()),
        ),
        (
            "get_status",
            status_number(operation.get_status()).to_string(),
        ),
        (
            "get_status_string",
            operation.get_status_string().to_owned(),
        ),
        ("is_finished", flag(operation.is_finished())),
    ];
    for (member, value) in values {
        rows.borrow_mut()
            .push((format!("get|{state} {member}"), value));
    }
}

fn setters(operation: &PrintOperation, state: &str, log: &Log, rows: &Rows) {
    log.take();
    let notes = || log.take().replace("notify:", "");
    for (member, property) in BOOLEAN_SETTERS {
        for (case, value) in BOOLEAN_CASES {
            let _ = match member {
                "set_embed_page_setup" => operation.set_embed_page_setup(value),
                "set_show_progress" => operation.set_show_progress(value),
                _ => operation.set_track_print_status(value),
            };
            let got = format!("{}|{}", property_text(operation, property), notes());
            rows.borrow_mut()
                .push((format!("set|{state} {member} {case}"), got));
        }
    }
    for (case, label) in LABEL_CASES {
        let _ = operation.set_custom_tab_label(label.map(str::to_owned));
        let got = format!(
            "{}|{}",
            property_text(operation, "custom-tab-label"),
            notes()
        );
        rows.borrow_mut()
            .push((format!("set|{state} set_custom_tab_label {case}"), got));
    }
}

/// Notify names as the probe joins them; the Log holds "notify:name" entries.
fn watch(operation: &PrintOperation, log: &Log) {
    let sink = log.clone();
    operation.connect_notify(move |change| sink.push(format!("notify:{}", change.name)));
}

fn made() -> PrintOperation {
    let operation = PrintOperation::new();
    operation.set_n_pages(1).unwrap();
    operation
}

fn export(operation: &PrintOperation, path: &Path) -> String {
    operation
        .set_export_filename(Some(path.to_string_lossy().into_owned()))
        .unwrap();
    let main_loop = MainLoop::new(MainContext::new());
    crate::gtk_k12_support::result_number(&operation.run(
        PrintAction::Export,
        None,
        Some(&main_loop),
    ))
    .to_string()
}

#[test]
fn print_operation_getters_and_setters_answer_like_gtk_in_every_run_state() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let directory = scratch_dir("gtk2-r07-printop");
    let rows: Rows = Rc::default();
    let log = Log::default();

    let operation = made();
    getters(&operation, "fresh", &rows);
    watch(&operation, &log);
    setters(&operation, "fresh", &log, &rows);

    let operation = made();
    watch(&operation, &log);
    let (sink, draw_log) = (rows.clone(), log.clone());
    operation.connect_draw_page(move |event| {
        if event.page == 0 {
            getters(&event.operation, "drawing", &sink);
            setters(&event.operation, "drawing", &draw_log, &sink);
        }
    });
    let result = export(&operation, &directory.join("printop.pdf"));
    rows.borrow_mut().push(("run|exported".to_owned(), result));
    getters(&operation, "exported", &rows);
    setters(&operation, "exported", &log, &rows);

    let operation = made();
    let result = export(
        &operation,
        &directory.join("missing-dir").join("printop.pdf"),
    );
    rows.borrow_mut().push(("run|failed".to_owned(), result));
    getters(&operation, "failed", &rows);
    watch(&operation, &log);
    setters(&operation, "failed", &log, &rows);

    let operation = made();
    operation.cancel();
    let result = export(&operation, &directory.join("printop-cancel.pdf"));
    rows.borrow_mut().push(("run|cancelled".to_owned(), result));
    getters(&operation, "cancelled", &rows);
    watch(&operation, &log);
    setters(&operation, "cancelled", &log, &rows);

    let (a, b) = (PrintOperation::new(), PrintOperation::new());
    a.set_embed_page_setup(true).unwrap();
    a.set_custom_tab_label(Some("A".to_owned())).unwrap();
    let independent = format!(
        "{} {}|{} {}",
        flag(a.get_embed_page_setup()),
        property_text(&a, "custom-tab-label"),
        flag(b.get_embed_page_setup()),
        property_text(&b, "custom-tab-label")
    );
    rows.borrow_mut()
        .push(("new|independent".to_owned(), independent));

    let mut sweep = Sweep::new("print operation members in every run state");
    for (key, got) in rows.borrow().iter() {
        sweep.check(key, "row", got.as_str(), table.want(key));
    }
    assert_eq!(
        sweep.rows(),
        table.rows().count(),
        "every probe row is swept"
    );
    sweep.finish();
}
