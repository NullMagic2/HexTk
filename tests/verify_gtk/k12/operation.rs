//! Module: hex_toolkit.tests.verify_gtk.k12.operation
//! Purpose: Sweep GtkPrintOperation: property defaults, typed and generic writes with their
//! notifies and guards, writes after a run, and export-to-PDF runs with the full signal,
//! notify, status and context log (plain, units, page setups, ignored page selection, pages set
//! in begin-print, stepwise pagination, per-page setups, cancel, deferred drawing, handlers
//! leaving mid-run, unwritable target, allow-async, unset page count, writes while drawing).
//! Created: 2026-11-24
//! Architecture: Rows come from probes/operation.out and probes/pdfpages.out (V/probes/gtk-k12).
//! Every run exports into the runner's scratch directory through run() on an explicit main loop;
//! no printer backend exists, so nothing can reach a printer or CUPS.

use crate::gtk_k12_support::{
    KEY_FIELDS, Log, d, flag, orientation_number, result_number, scratch_dir, status_number,
    unit_number,
};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::print_settings::{
    PageOrientation, PageSetup, PaperDefaults, PaperSize, PrintSettings,
};
use hex_toolkit::printing::{
    PrintAction, PrintContext, PrintCoordinateUnit, PrintError, PrintOperation, PrintPropertyValue,
    PrintTextServices,
};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::{
    FlattenOptions, PathCommand, PathFillRule, PathPoint, PathSnapshot,
};
use hex_toolkit::vector_render::VectorFill;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/operation.out");
const PDF_TABLE: &str = include_str!("probes/pdfpages.out");
const JOB_NAME: &str = "probe";
const PROPERTIES: [&str; 17] = [
    "allow-async",
    "current-page",
    "custom-tab-label",
    "default-page-setup",
    "embed-page-setup",
    "export-filename",
    "has-selection",
    "n-pages",
    "n-pages-to-print",
    "print-settings",
    "show-progress",
    "status",
    "status-string",
    "support-selection",
    "track-print-status",
    "unit",
    "use-full-page",
];
/// Rows writing the same GObject twice: HexTk's setters take page setups and settings by value,
/// so "the same object" cannot be passed again; each write is GTK's distinct-object case.
const SAME_OBJECT_ROWS: [&str; 2] = ["default_page_setup equal", "print_settings equal"];
/// g_object_set of two properties at once (frozen notifies, emitted in reverse): HexTk's
/// set_property writes one property per call, so these rows have no HexTk twin.
const MULTI_PROPERTY_ROWS: [&str; 2] = ["two changes", "one equal one same"];
/// cairo's PDF surface always writes one page, so a run that drew nothing leaves a blank page;
/// HexTk's PDF of such a run has no page.
const CAIRO_BLANK_PAGE_RUNS: [&str; 2] = ["cancelled-before-run", "n-pages-unset"];
/// The probe's rectangle in draw-page: x, y, width, height in the context's unit.
const RECTANGLE: [f64; 4] = [10.0, 10.0, 50.0, 40.0];

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

const UNITS: [PrintCoordinateUnit; 4] = [
    PrintCoordinateUnit::Pixels,
    PrintCoordinateUnit::Points,
    PrintCoordinateUnit::Inches,
    PrintCoordinateUnit::Millimeters,
];

/// The GError GTK sets: an unwritable export is GTK_PRINT_ERROR_GENERAL; other refusals set none.
fn error_name(error: Option<&PrintError>) -> &'static str {
    match error {
        Some(PrintError::Io(_)) => "gtk-print-error-quark:0",
        _ => "ok",
    }
}

fn property_text(operation: &PrintOperation, name: &str) -> String {
    match operation.property(name).expect("known property") {
        PrintPropertyValue::Bool(value) => flag(value),
        PrintPropertyValue::Number(value) => value.to_string(),
        PrintPropertyValue::Text(value) => value.unwrap_or_else(|| "null".to_owned()),
        PrintPropertyValue::Setup(value) => if value.is_some() { "obj" } else { "null" }.to_owned(),
        PrintPropertyValue::Settings(value) => {
            if value.is_some() { "obj" } else { "null" }.to_owned()
        }
        PrintPropertyValue::Unit(unit) => unit_number(unit).to_string(),
        PrintPropertyValue::Status(status) => status_number(status).to_string(),
    }
}

fn watch(operation: &PrintOperation, log: &Log) {
    let sink = log.clone();
    operation.connect_notify(move |change| sink.push(format!("notify:{}", change.name)));
}

fn a4_setup() -> PageSetup {
    PageSetup::new_with_defaults(&PaperDefaults::from_locale(Some("C"), Some((210, 297))))
}

#[test]
fn print_operation_property_defaults_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PrintOperation property defaults");
    let operation = PrintOperation::new();
    for name in PROPERTIES {
        sweep.check(
            name,
            "default",
            property_text(&operation, name),
            table.want(&format!("default|{name}")).to_owned(),
        );
    }
    let status = format!(
        "{}|{}",
        status_number(operation.get_status()),
        operation.get_status_string()
    );
    sweep.check("status", "initial", status, "0|".to_owned());
    sweep.check("is_finished", "initial", operation.is_finished(), false);
    sweep.check(
        "get_error",
        "initial",
        operation.get_error().is_none(),
        true,
    );
    sweep.finish();
}

#[test]
fn print_operation_property_writes_and_guards_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PrintOperation properties");
    let operation = PrintOperation::new();
    for name in PROPERTIES {
        sweep.check(
            name,
            "default",
            property_text(&operation, name),
            table.want(&format!("default|{name}")).to_owned(),
        );
    }
    let log = Log::default();
    watch(&operation, &log);
    let typed: Vec<(&str, Box<dyn Fn(&PrintOperation) -> Result<(), PrintError>>)> = vec![
        ("allow_async", Box::new(|op| op.set_allow_async(true))),
        ("n_pages", Box::new(|op| op.set_n_pages(5))),
        ("current_page", Box::new(|op| op.set_current_page(2))),
        (
            "custom_tab_label",
            Box::new(|op| op.set_custom_tab_label(Some("Tab".to_owned()))),
        ),
        (
            "embed_page_setup",
            Box::new(|op| op.set_embed_page_setup(true)),
        ),
        (
            "export_filename",
            Box::new(|op| op.set_export_filename(Some("a.pdf".to_owned()))),
        ),
        ("has_selection", Box::new(|op| op.set_has_selection(true))),
        ("job_name", Box::new(|op| op.set_job_name("job".to_owned()))),
        ("show_progress", Box::new(|op| op.set_show_progress(true))),
        (
            "support_selection",
            Box::new(|op| op.set_support_selection(true)),
        ),
        (
            "track_print_status",
            Box::new(|op| op.set_track_print_status(true)),
        ),
        (
            "unit",
            Box::new(|op| op.set_unit(PrintCoordinateUnit::Millimeters)),
        ),
        ("use_full_page", Box::new(|op| op.set_use_full_page(true))),
        (
            "default_page_setup",
            Box::new(|op| op.set_default_page_setup(Some(a4_setup()))),
        ),
    ];
    for (name, write) in &typed {
        for step in ["first", "equal"] {
            let case = format!("{name} {step}");
            write(&operation).unwrap();
            let got = log.take();
            if SAME_OBJECT_ROWS.contains(&case.as_str()) {
                continue;
            }
            sweep.check(
                "setter",
                &case,
                got,
                table.want(&format!("setter|{case}")).to_owned(),
            );
        }
    }
    let object_steps: Vec<(&str, Box<dyn Fn(&PrintOperation) -> Result<(), PrintError>>)> = vec![
        (
            "default_page_setup equal copy",
            Box::new(|op| op.set_default_page_setup(Some(a4_setup()))),
        ),
        (
            "default_page_setup null",
            Box::new(|op| op.set_default_page_setup(None)),
        ),
        (
            "default_page_setup null again",
            Box::new(|op| op.set_default_page_setup(None)),
        ),
        (
            "print_settings first",
            Box::new(|op| op.set_print_settings(Some(PrintSettings::new()))),
        ),
        (
            "print_settings equal",
            Box::new(|op| op.set_print_settings(Some(PrintSettings::new()))),
        ),
        (
            "print_settings null",
            Box::new(|op| op.set_print_settings(None)),
        ),
        (
            "print_settings null again",
            Box::new(|op| op.set_print_settings(None)),
        ),
    ];
    for (case, write) in &object_steps {
        write(&operation).unwrap();
        let got = log.take();
        if !SAME_OBJECT_ROWS.contains(case) {
            sweep.check(
                "setter",
                case,
                got,
                table.want(&format!("setter|{case}")).to_owned(),
            );
        }
    }
    operation.set_custom_tab_label(None).unwrap();
    let got = format!(
        "{}|{}",
        log.take(),
        property_text(&operation, "custom-tab-label")
    );
    sweep.check(
        "setter",
        "custom_tab_label null",
        got,
        table.want("setter|custom_tab_label null").to_owned(),
    );
    operation.set_export_filename(None).unwrap();
    let got = format!(
        "{}|{}",
        log.take(),
        property_text(&operation, "export-filename")
    );
    sweep.check(
        "setter",
        "export_filename null",
        got,
        table.want("setter|export_filename null").to_owned(),
    );
    let generic = [
        (
            "allow-async equal",
            "allow-async",
            PrintPropertyValue::Bool(true),
        ),
        ("n-pages equal", "n-pages", PrintPropertyValue::Number(5)),
        (
            "current-page equal",
            "current-page",
            PrintPropertyValue::Number(2),
        ),
        (
            "unit equal",
            "unit",
            PrintPropertyValue::Unit(PrintCoordinateUnit::Millimeters),
        ),
        (
            "use-full-page equal",
            "use-full-page",
            PrintPropertyValue::Bool(true),
        ),
        (
            "job-name equal",
            "job-name",
            PrintPropertyValue::Text(Some("job".to_owned())),
        ),
    ];
    for (case, name, value) in generic {
        operation.set_property(name, value).unwrap();
        sweep.check(
            "set_property",
            case,
            log.take(),
            table.want(&format!("gset|{case}")).to_owned(),
        );
    }
    for case in MULTI_PROPERTY_ROWS {
        assert!(
            !table.want(&format!("gset|{case}")).is_empty(),
            "GTK's {case} row is recorded"
        );
    }
    let guards: Vec<(
        &str,
        &str,
        Box<dyn Fn(&PrintOperation) -> Result<(), PrintError>>,
    )> = vec![
        ("n_pages 0", "n-pages", Box::new(|op| op.set_n_pages(0))),
        ("n_pages -3", "n-pages", Box::new(|op| op.set_n_pages(-3))),
        (
            "n_pages below current",
            "n-pages",
            Box::new(|op| op.set_n_pages(2)),
        ),
        (
            "current_page -1",
            "current-page",
            Box::new(|op| op.set_current_page(-1)),
        ),
        (
            "current_page = n_pages",
            "current-page",
            Box::new(|op| op.set_current_page(5)),
        ),
        (
            "current_page last",
            "current-page",
            Box::new(|op| op.set_current_page(4)),
        ),
        (
            "job_name null",
            "job-name",
            Box::new(|op| op.set_property("job-name", PrintPropertyValue::Text(None))),
        ),
    ];
    for (case, name, write) in &guards {
        let refused = write(&operation).is_err();
        let got = format!("{}|{}", log.take(), property_text(&operation, name));
        sweep.check(
            "guard",
            case,
            got,
            table.want(&format!("guard|{case}")).to_owned(),
        );
        sweep.check("guard refused", case, refused, *case != "current_page last");
    }
    for (index, unit) in UNITS.iter().enumerate() {
        operation.set_unit(*unit).unwrap();
        let got = format!("{}|{}", log.take(), property_text(&operation, "unit"));
        sweep.check(
            "unit",
            &index.to_string(),
            got,
            table.want(&format!("unit|{index}")).to_owned(),
        );
    }
    sweep.finish();
}

/// The probe's per-run switches (struct Run in operation.c).
#[derive(Clone, Copy, Default)]
struct Hooks {
    cancel_at: Option<i32>,
    defer: bool,
    pages_in_begin: Option<i32>,
    paginate_steps: Option<u32>,
    landscape_page: Option<i32>,
    disconnect_draw: bool,
    context_log: bool,
    write_in_draw: bool,
}

fn context_text(where_: &str, context: &PrintContext) -> String {
    let setup = context.get_page_setup();
    format!(
        "ctx-{where_}:{}/{}/{}/{}/hm={}/{}/{}",
        d(context.get_width()),
        d(context.get_height()),
        d(context.get_dpi_x()),
        d(context.get_dpi_y()),
        flag(context.get_hard_margins().is_some()),
        orientation_number(setup.get_orientation()),
        setup.get_paper_size().name()
    )
}

fn rectangle_fill() -> VectorFill {
    let [x, y, width, height] = RECTANGLE;
    let point = |px: f64, py: f64| PathPoint::new(px, py).unwrap();
    let commands = vec![
        PathCommand::Move(point(x, y)),
        PathCommand::Line(point(x + width, y)),
        PathCommand::Line(point(x + width, y + height)),
        PathCommand::Line(point(x, y + height)),
        PathCommand::Close,
    ];
    let path = PathSnapshot::from_commands(commands)
        .unwrap()
        .flatten(FlattenOptions::default())
        .unwrap();
    VectorFill {
        path: Arc::new(path),
        color: ProfiledColor::from_pixel(RgbaPixel::new(255, 0, 0, 255), RgbProfile::Srgb),
        rule: PathFillRule::NonZero,
    }
}

/// One probe run: the operation with the probe's handlers, logging into log.
struct Rig {
    operation: PrintOperation,
    log: Log,
    main_loop: MainLoop,
    kept: Rc<RefCell<Option<PrintContext>>>,
}

impl Rig {
    fn new(pages: Option<i32>, hooks: Hooks) -> Self {
        let operation = PrintOperation::new();
        let log = Log::default();
        let main_loop = MainLoop::new(MainContext::new());
        if let Some(pages) = pages {
            operation.set_n_pages(pages).unwrap();
        }
        operation.set_job_name(JOB_NAME.to_owned()).unwrap();
        watch(&operation, &log);
        let sink = log.clone();
        operation.connect_begin_print(move |event| {
            let op = &event.operation;
            sink.push(format!(
                "begin-print:{}:{}",
                status_number(op.get_status()),
                op.get_n_pages_to_print()
            ));
            if hooks.context_log {
                sink.push(context_text("begin", &event.context));
            }
            if let Some(pages) = hooks.pages_in_begin {
                op.set_n_pages(pages).unwrap();
            }
        });
        if let Some(steps) = hooks.paginate_steps {
            let (sink, calls) = (log.clone(), Cell::new(0));
            operation.connect_paginate(move |_| {
                calls.set(calls.get() + 1);
                sink.push(format!("paginate:{}", calls.get()));
                calls.get() >= steps
            });
        }
        let sink = log.clone();
        operation.connect_request_page_setup(move |event| {
            sink.push(format!("request-page-setup:{}", event.page));
            if Some(event.page) == hooks.landscape_page {
                let mut setup = event.context.get_page_setup();
                setup.set_orientation(PageOrientation::Landscape);
                event.context.set_page_setup(setup).unwrap();
            }
        });
        let draw_id: Rc<Cell<Option<HandlerId>>> = Rc::new(Cell::new(None));
        let kept: Rc<RefCell<Option<PrintContext>>> = Rc::default();
        let (sink, own_id, idle_loop, keep) = (
            log.clone(),
            draw_id.clone(),
            main_loop.clone(),
            kept.clone(),
        );
        let id = operation.connect_draw_page(move |event| {
            let op = &event.operation;
            keep.borrow_mut()
                .get_or_insert_with(|| event.context.clone());
            sink.push(format!(
                "draw-page:{}:{}",
                event.page,
                status_number(op.get_status())
            ));
            if hooks.context_log {
                sink.push(context_text("draw", &event.context));
            }
            event.context.fill(rectangle_fill()).unwrap();
            if Some(event.page) == hooks.cancel_at {
                sink.push("cancel".to_owned());
                op.cancel();
            }
            if hooks.defer {
                op.set_defer_drawing().unwrap();
                let (later, sink) = (op.clone(), sink.clone());
                idle_loop
                    .idle_add(move || {
                        sink.push("draw-page-finish".to_owned());
                        later.draw_page_finish().unwrap();
                        false
                    })
                    .unwrap();
            }
            if hooks.write_in_draw && event.page == 0 {
                op.set_unit(PrintCoordinateUnit::Millimeters).unwrap();
                op.set_use_full_page(true).unwrap();
                op.set_n_pages(5).unwrap();
                op.set_job_name("renamed".to_owned()).unwrap();
            }
            if hooks.disconnect_draw {
                sink.push("disconnect".to_owned());
                if let Some(id) = own_id.get() {
                    op.disconnect(id);
                }
            }
        });
        draw_id.set(Some(id));
        let sink = log.clone();
        operation.connect_end_print(move |event| {
            sink.push(format!(
                "end-print:{}",
                status_number(event.operation.get_status())
            ));
        });
        let sink = log.clone();
        operation.connect_done(move |event| {
            let op = &event.operation;
            let result = result_number(&Ok(event.result));
            sink.push(format!(
                "done:{result}:{}:{}",
                status_number(op.get_status()),
                flag(op.is_finished())
            ));
        });
        let sink = log.clone();
        operation.connect_status_changed(move |op| {
            sink.push(format!(
                "status-changed:{}:{}",
                status_number(op.get_status()),
                op.get_status_string()
            ));
        });
        log.take();
        Self {
            operation,
            log,
            main_loop,
            kept,
        }
    }

    /// Exports into directory/<name with dashes>.pdf (or the given target) and returns the
    /// probe's run, after and error rows.
    fn run(&self, name: &str, directory: &Path, target: Option<PathBuf>) -> [String; 3] {
        let path =
            target.unwrap_or_else(|| directory.join(format!("{}.pdf", name.replace(' ', "-"))));
        self.operation
            .set_export_filename(Some(path.to_string_lossy().into_owned()))
            .unwrap();
        self.log.take();
        let result = self
            .operation
            .run(PrintAction::Export, None, Some(&self.main_loop));
        let error = result.as_ref().err().cloned();
        let run = format!(
            "{}|{}|{}",
            result_number(&result),
            error_name(error.as_ref()),
            self.log.take()
        );
        let op = &self.operation;
        let after = format!(
            "{}|{}|{}|{}|{}",
            self.log.take(),
            status_number(op.get_status()),
            flag(op.is_finished()),
            op.get_n_pages_to_print(),
            if path.exists() { "file" } else { "nofile" }
        );
        let error = error_name(op.get_error().as_ref()).to_owned();
        [run, after, error]
    }
}

fn check_run(sweep: &mut Sweep, table: &ProbeTable, name: &str, rows: &[String; 3]) {
    for (group, got) in ["run", "after", "error"].iter().zip(rows) {
        sweep.check(
            name,
            group,
            got.clone(),
            table.want(&format!("{group}|{name}")).to_owned(),
        );
    }
}

fn settings_with(
    entries: &[(&str, &str)],
    copies: i32,
    collate: bool,
    reverse: bool,
) -> PrintSettings {
    let mut settings = PrintSettings::new();
    for (key, value) in entries {
        settings.set(key, Some(value));
    }
    settings.set_n_copies(copies);
    settings.set_collate(collate);
    settings.set_reverse(reverse);
    settings
}

#[test]
fn print_operation_export_runs_match_gtk_signal_order() {
    let table = table();
    let directory = scratch_dir("operation-runs");
    let mut sweep = Sweep::new("PrintOperation export runs");
    let logged = Hooks {
        context_log: true,
        ..Hooks::default()
    };
    let plain = Rig::new(Some(3), logged);
    plain.operation.set_text_services(PrintTextServices {
        font_map: Some(crate::fixture::fixture_font_map()),
        render: None,
    });
    check_run(
        &mut sweep,
        &table,
        "plain",
        &plain.run("plain", &directory, None),
    );
    let op = &plain.operation;
    op.set_job_name("after".to_owned()).unwrap();
    sweep.check(
        "finished",
        "job_name",
        format!("{}|{}", plain.log.take(), property_text(op, "job-name")),
        table.want("finished|job_name").to_owned(),
    );
    op.set_n_pages(7).unwrap();
    sweep.check(
        "finished",
        "n_pages",
        format!("{}|{}", plain.log.take(), property_text(op, "n-pages")),
        table.want("finished|n_pages").to_owned(),
    );
    op.set_unit(PrintCoordinateUnit::Inches).unwrap();
    sweep.check(
        "finished",
        "unit",
        format!("{}|{}", plain.log.take(), property_text(op, "unit")),
        table.want("finished|unit").to_owned(),
    );
    let kept = plain.kept.borrow().clone().expect("a draw-page context");
    let got = format!(
        "{}/{}/{}/{}/hm={}/fontmap={}",
        d(kept.get_width()),
        d(kept.get_height()),
        d(kept.get_dpi_x()),
        d(kept.get_dpi_y()),
        flag(kept.get_hard_margins().is_some()),
        flag(kept.get_pango_fontmap().is_some())
    );
    sweep.check(
        "finished",
        "context",
        got,
        table.want("finished|context").to_owned(),
    );
    op.cancel();
    sweep.check(
        "finished",
        "cancel",
        format!("{}|{}", plain.log.take(), status_number(op.get_status())),
        table.want("finished|cancel").to_owned(),
    );
    type Write = Box<dyn Fn(&PrintOperation) -> Result<(), PrintError>>;
    let writes: Vec<(&str, &str, Write)> = vec![
        (
            "allow_async",
            "allow-async",
            Box::new(|op| op.set_allow_async(true)),
        ),
        (
            "current_page",
            "current-page",
            Box::new(|op| op.set_current_page(1)),
        ),
        (
            "custom_tab_label",
            "custom-tab-label",
            Box::new(|op| op.set_custom_tab_label(Some("T2".to_owned()))),
        ),
        (
            "default_page_setup",
            "default-page-setup",
            Box::new(|op| op.set_default_page_setup(Some(a4_setup()))),
        ),
        (
            "embed_page_setup",
            "embed-page-setup",
            Box::new(|op| op.set_embed_page_setup(true)),
        ),
        (
            "export_filename",
            "export-filename",
            Box::new(|op| op.set_export_filename(Some("b.pdf".to_owned()))),
        ),
        (
            "has_selection",
            "has-selection",
            Box::new(|op| op.set_has_selection(true)),
        ),
        (
            "print_settings",
            "print-settings",
            Box::new(|op| op.set_print_settings(Some(PrintSettings::new()))),
        ),
        (
            "show_progress",
            "show-progress",
            Box::new(|op| op.set_show_progress(true)),
        ),
        (
            "support_selection",
            "support-selection",
            Box::new(|op| op.set_support_selection(true)),
        ),
        (
            "track_print_status",
            "track-print-status",
            Box::new(|op| op.set_track_print_status(true)),
        ),
        (
            "use_full_page",
            "use-full-page",
            Box::new(|op| op.set_use_full_page(true)),
        ),
    ];
    for (case, name, write) in &writes {
        write(op).unwrap();
        let got = format!("{}|{}", plain.log.take(), property_text(op, name));
        sweep.check(
            "finished",
            case,
            got,
            table.want(&format!("finished|{case}")).to_owned(),
        );
    }
    let getters = format!(
        "{}|{}|{}|{}|{}",
        flag(op.get_default_page_setup().is_some()),
        flag(op.get_print_settings().is_some()),
        flag(op.get_embed_page_setup()),
        flag(op.get_has_selection()),
        flag(op.get_support_selection())
    );
    sweep.check(
        "finished",
        "getters",
        getters,
        table.want("finished|getters").to_owned(),
    );
    let again = op.run(PrintAction::Export, None, Some(&plain.main_loop));
    let got = format!(
        "{}|{}|{}",
        result_number(&again),
        error_name(None),
        plain.log.take()
    );
    sweep.check(
        "finished",
        "run again",
        got,
        table.want("finished|run again").to_owned(),
    );

    let rig = Rig::new(Some(2), logged);
    rig.operation
        .set_unit(PrintCoordinateUnit::Millimeters)
        .unwrap();
    rig.operation.set_use_full_page(true).unwrap();
    check_run(
        &mut sweep,
        &table,
        "mm full page",
        &rig.run("mm full page", &directory, None),
    );
    let rig = Rig::new(Some(2), logged);
    rig.operation.set_unit(PrintCoordinateUnit::Inches).unwrap();
    let mut setup = a4_setup();
    setup.set_paper_size_and_default_margins(&PaperSize::new(Some("na_letter")));
    setup.set_orientation(PageOrientation::Landscape);
    rig.operation.set_default_page_setup(Some(setup)).unwrap();
    check_run(
        &mut sweep,
        &table,
        "inch letter landscape",
        &rig.run("inch letter landscape", &directory, None),
    );
    let rig = Rig::new(Some(2), logged);
    let mut settings = PrintSettings::new();
    settings.set_resolution(600);
    rig.operation.set_print_settings(Some(settings)).unwrap();
    check_run(
        &mut sweep,
        &table,
        "settings resolution 600",
        &rig.run("settings resolution 600", &directory, None),
    );
    sweep.finish();
}

#[test]
fn print_operation_export_ignores_the_settings_page_selection_like_gtk() {
    let table = table();
    let directory = scratch_dir("operation-selection");
    let mut sweep = Sweep::new("PrintOperation export selection");
    let cases: [(&str, &[(&str, &str)], i32, bool, bool, Option<i32>, bool); 11] = [
        (
            "ranges",
            &[("print-pages", "ranges"), ("page-ranges", "0,2-3")],
            1,
            true,
            false,
            None,
            false,
        ),
        (
            "ranges out of bounds",
            &[("print-pages", "ranges"), ("page-ranges", "3-9,1")],
            1,
            true,
            false,
            None,
            false,
        ),
        ("copies collate", &[], 2, true, false, None, false),
        ("copies uncollated", &[], 2, false, false, None, false),
        ("reverse", &[], 1, true, true, None, false),
        ("even", &[("page-set", "even")], 1, true, false, None, false),
        (
            "odd reverse",
            &[("page-set", "odd")],
            1,
            true,
            true,
            None,
            false,
        ),
        (
            "current",
            &[("print-pages", "current")],
            1,
            true,
            false,
            Some(2),
            false,
        ),
        (
            "current unset",
            &[("print-pages", "current")],
            1,
            true,
            false,
            None,
            false,
        ),
        (
            "ranges empty",
            &[("print-pages", "ranges"), ("page-ranges", "")],
            1,
            true,
            false,
            None,
            false,
        ),
        (
            "selection",
            &[("print-pages", "selection")],
            1,
            true,
            false,
            None,
            true,
        ),
    ];
    for (name, entries, copies, collate, reverse, current, selection) in cases {
        let rig = Rig::new(Some(4), Hooks::default());
        rig.operation
            .set_print_settings(Some(settings_with(entries, copies, collate, reverse)))
            .unwrap();
        if let Some(page) = current {
            rig.operation.set_current_page(page).unwrap();
        }
        if selection {
            rig.operation.set_support_selection(true).unwrap();
            rig.operation.set_has_selection(true).unwrap();
        }
        check_run(&mut sweep, &table, name, &rig.run(name, &directory, None));
    }
    sweep.finish();
}

#[test]
fn print_operation_pagination_cancel_defer_and_error_runs_match_gtk() {
    let table = table();
    let directory = scratch_dir("operation-paths");
    let mut sweep = Sweep::new("PrintOperation run paths");
    let runs: [(&str, Option<i32>, Hooks); 8] = [
        (
            "pages set in begin-print",
            None,
            Hooks {
                pages_in_begin: Some(2),
                ..Hooks::default()
            },
        ),
        (
            "paginate in steps",
            Some(2),
            Hooks {
                paginate_steps: Some(3),
                ..Hooks::default()
            },
        ),
        (
            "request-page-setup landscape",
            Some(3),
            Hooks {
                landscape_page: Some(1),
                context_log: true,
                ..Hooks::default()
            },
        ),
        (
            "cancel in draw-page",
            Some(3),
            Hooks {
                cancel_at: Some(1),
                ..Hooks::default()
            },
        ),
        (
            "deferred drawing",
            Some(2),
            Hooks {
                defer: true,
                ..Hooks::default()
            },
        ),
        (
            "draw handler disconnects itself",
            Some(3),
            Hooks {
                disconnect_draw: true,
                ..Hooks::default()
            },
        ),
        ("n-pages unset", None, Hooks::default()),
        (
            "writes in draw-page",
            Some(2),
            Hooks {
                write_in_draw: true,
                context_log: true,
                ..Hooks::default()
            },
        ),
    ];
    for (name, pages, hooks) in runs {
        let rig = Rig::new(pages, hooks);
        check_run(&mut sweep, &table, name, &rig.run(name, &directory, None));
    }
    let rig = Rig::new(Some(2), Hooks::default());
    let target = directory.join("no/such/dir/x.pdf");
    let rows = rig.run("unwritable target", &directory, Some(target));
    check_run(&mut sweep, &table, "unwritable target", &rows);
    let rig = Rig::new(Some(2), Hooks::default());
    rig.operation.set_allow_async(true).unwrap();
    check_run(
        &mut sweep,
        &table,
        "allow async",
        &rig.run("allow async", &directory, None),
    );
    let rig = Rig::new(Some(2), Hooks::default());
    let op = &rig.operation;
    let got = format!(
        "{}|{}|{}",
        op.get_n_pages_to_print(),
        status_number(op.get_status()),
        op.get_status_string()
    );
    sweep.check(
        "before",
        "n_pages_to_print",
        got,
        table.want("before|n_pages_to_print").to_owned(),
    );
    op.cancel();
    let got = format!("{}|{}", rig.log.take(), status_number(op.get_status()));
    sweep.check(
        "before",
        "cancel",
        got,
        table.want("before|cancel").to_owned(),
    );
    check_run(
        &mut sweep,
        &table,
        "cancelled before run",
        &rig.run("cancelled before run", &directory, None),
    );
    sweep.finish();
}

/// Page count and rounded MediaBox sizes of a HexTk PDF (uncompressed page dictionaries).
fn pdf_pages(bytes: &[u8]) -> (usize, Vec<String>, usize) {
    let text = String::from_utf8_lossy(bytes);
    let mut sizes = Vec::new();
    for page in text.split("/Type /Page ").skip(1) {
        let boxed = page
            .split_once("/MediaBox [")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(numbers, _)| {
                numbers
                    .split_whitespace()
                    .filter_map(|n| n.parse::<f64>().ok())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if let [x0, y0, x1, y1] = boxed[..] {
            sizes.push(format!("{:.0}x{:.0}", x1 - x0, y1 - y0));
        }
    }
    let fills = text.matches(" rg\n").count();
    (sizes.len(), sizes, fills)
}

#[test]
fn print_operation_exported_pdfs_match_gtk_page_structure() {
    let table = ProbeTable::parse(PDF_TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("PrintOperation PDF structure");
    let directory = scratch_dir("operation-pdfs");
    let runs: [(&str, Option<i32>, Hooks); 6] = [
        ("plain", Some(3), Hooks::default()),
        (
            "request-page-setup landscape",
            Some(3),
            Hooks {
                landscape_page: Some(1),
                ..Hooks::default()
            },
        ),
        (
            "cancel in draw-page",
            Some(3),
            Hooks {
                cancel_at: Some(1),
                ..Hooks::default()
            },
        ),
        (
            "deferred drawing",
            Some(2),
            Hooks {
                defer: true,
                ..Hooks::default()
            },
        ),
        ("cancelled before run", Some(2), Hooks::default()),
        ("n-pages unset", None, Hooks::default()),
    ];
    for (name, pages, hooks) in runs {
        let rig = Rig::new(pages, hooks);
        if name == "cancelled before run" {
            rig.operation.cancel();
        }
        rig.run(name, &directory, None);
        let slug = name.replace(' ', "-");
        let bytes = std::fs::read(directory.join(format!("{slug}.pdf"))).unwrap();
        sweep.check(&slug, "starts as PDF", bytes.starts_with(b"%PDF"), true);
        let (count, sizes, fills) = pdf_pages(&bytes);
        let want = table.want(&format!("pdf|{slug}"));
        let fields: Vec<&str> = want.split('|').collect();
        if CAIRO_BLANK_PAGE_RUNS.contains(&slug.as_str()) {
            assert_eq!(fields[0], "1", "cairo's blank page for {slug} as recorded");
            sweep.check(&slug, "pages", count, 0);
            continue;
        }
        sweep.check(&slug, "pages", count.to_string(), fields[0].to_owned());
        sweep.check(&slug, "sizes", sizes.join(";"), fields[1].to_owned());
        sweep.check(&slug, "every page drew its rectangle", fills, count);
    }
    sweep.finish();
}

#[test]
fn print_error_domain_is_stable_and_shared_by_every_print_error() {
    use hex_toolkit::{ToolkitDomainError, print_error_quark, recent_manager_error_quark};
    assert_eq!(
        print_error_quark(),
        print_error_quark(),
        "the domain is stable"
    );
    assert_ne!(
        print_error_quark(),
        recent_manager_error_quark(),
        "and distinct"
    );
    // GTK's domain is gtk-print-error-quark (the probes' error rows); HexTk names its own.
    assert_eq!(print_error_quark().name(), "hex-toolkit-print-error");
    let errors = [
        PrintError::InvalidValue,
        PrintError::WrongPhase,
        PrintError::Stale,
        PrintError::Cancelled,
        PrintError::Unsupported("printer backend"),
        PrintError::Backend(String::new()),
        PrintError::Io(String::new()),
    ];
    for error in errors {
        assert_eq!(
            error.domain(),
            print_error_quark(),
            "{error:?} is a print error"
        );
    }
}
