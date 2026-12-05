//! Module: hex_toolkit.tests.verify_gtk.k12.vfuncs
//! Purpose: Check GtkPrintOperation's class handlers through a PrintOperationClass: their order
//! after the signal handlers (run-last), paginate taken from the first handler only, the class
//! preview claiming a preview, custom-widget handlers never run outside the print dialog, and
//! the print-dialog path with a recording backend.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/vfuncs.out (V/probes/gtk-k12/vfuncs.c, a C subclass). The
//! dialog-path test drives a PrintBackend that only records calls (no printer exists); GTK's
//! order there is from gtkprintoperation.c, not probed (its dialog needs a real print backend).

use crate::gtk_k12_support::{KEY_FIELDS, Log, result_number, scratch_dir, status_number};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterSurface};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::print_settings::{PageSetup, PrintSettings};
use hex_toolkit::printing::{
    PrintAction, PrintBackend, PrintContext, PrintError, PrintOperation, PrintOperationClass,
    PrintProperties, PrintResult, PrintStatus,
};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/vfuncs.out");
const PAGES: i32 = 2;
const RASTER_SIDE: u32 = 20;
const PREVIEW_DPI: f64 = 72.0;
/// The probe's paginate switches: the class reports done after this many calls, a handler that
/// starts with FALSE reports done on its third call.
const CLASS_DONE_AFTER: u32 = 1;
const CLASS_NEVER_DONE: u32 = 99;
const CLASS_DONE_LATE: u32 = 3;
const HANDLER_DONE_AFTER: u32 = 3;

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

/// The probe's subclass: every class handler logs "class:<name>".
struct ProbeClass {
    log: Log,
    paginate_done_after: u32,
    paginate_calls: Cell<u32>,
    raster: GdkRasterContext,
}

impl PrintOperationClass for ProbeClass {
    fn begin_print(&self, _: &PrintOperation, _: &PrintContext) -> Result<(), PrintError> {
        self.log.push("class:begin-print".to_owned());
        Ok(())
    }

    fn paginate(&self, _: &PrintOperation, _: &PrintContext) -> Result<bool, PrintError> {
        self.paginate_calls.set(self.paginate_calls.get() + 1);
        self.log.push("class:paginate".to_owned());
        Ok(self.paginate_calls.get() >= self.paginate_done_after)
    }

    fn request_page_setup(
        &self,
        _: &PrintOperation,
        _: &PrintContext,
        page: i32,
    ) -> Result<(), PrintError> {
        self.log.push(format!("class:request-page-setup:{page}"));
        Ok(())
    }

    fn draw_page(&self, _: &PrintOperation, _: &PrintContext, page: i32) -> Result<(), PrintError> {
        self.log.push(format!("class:draw-page:{page}"));
        Ok(())
    }

    fn end_print(&self, _: &PrintOperation, _: &PrintContext) -> Result<(), PrintError> {
        self.log.push("class:end-print".to_owned());
        Ok(())
    }

    fn done(&self, _: &PrintOperation, result: PrintResult) -> Result<(), PrintError> {
        self.log
            .push(format!("class:done:{}", result_number(&Ok(result))));
        Ok(())
    }

    fn status_changed(&self, operation: &PrintOperation) -> Result<(), PrintError> {
        let status = status_number(operation.get_status());
        self.log.push(format!("class:status-changed:{status}"));
        Ok(())
    }

    fn create_custom_widget(&self, _: &PrintOperation) -> Result<Option<OwnedWidget>, PrintError> {
        self.log.push("class:create-custom-widget".to_owned());
        Ok(None)
    }

    fn custom_widget_apply(&self, _: &PrintOperation, _: &OwnedWidget) -> Result<(), PrintError> {
        self.log.push("class:custom-widget-apply".to_owned());
        Ok(())
    }

    fn update_custom_widget(
        &self,
        _: &PrintOperation,
        _: &OwnedWidget,
        _: &PageSetup,
        _: &PrintSettings,
    ) -> Result<(), PrintError> {
        self.log.push("class:update-custom-widget".to_owned());
        Ok(())
    }

    /// Claims the preview, binds a raster target and renders page 0 when ready, then ends.
    fn preview(
        &self,
        operation: &PrintOperation,
        context: &PrintContext,
    ) -> Result<bool, PrintError> {
        self.log.push("class:preview".to_owned());
        context.set_cairo_context(&self.raster, PREVIEW_DPI, PREVIEW_DPI)?;
        let sink = self.log.clone();
        operation.preview().connect_ready(move |event| {
            sink.push("ready".to_owned());
            let _ = event.preview.render_page(0);
            let _ = event.preview.end_preview();
        });
        Ok(true)
    }
}

fn raster() -> GdkRasterContext {
    let surface = GdkRasterSurface::allocate(
        PixelDimensions::new(RASTER_SIDE, RASTER_SIDE).unwrap(),
        ScaleFactor::new(1, 1).unwrap(),
        RgbProfile::Srgb,
        GdkRasterContent::ColorAlpha,
    )
    .unwrap();
    GdkRasterContext::new(&surface).unwrap()
}

/// Connects the probe's "signal:<name>" handlers (paginate separately).
fn connect_signals(operation: &PrintOperation, log: &Log) {
    let sink = log.clone();
    operation.connect_begin_print(move |_| sink.push("signal:begin-print".to_owned()));
    let sink = log.clone();
    operation.connect_request_page_setup(move |event| {
        sink.push(format!("signal:request-page-setup:{}", event.page))
    });
    let sink = log.clone();
    operation.connect_draw_page(move |event| sink.push(format!("signal:draw-page:{}", event.page)));
    let sink = log.clone();
    operation.connect_end_print(move |_| sink.push("signal:end-print".to_owned()));
    let sink = log.clone();
    operation.connect_done(move |event| {
        sink.push(format!("signal:done:{}", result_number(&Ok(event.result))))
    });
    let sink = log.clone();
    operation.connect_status_changed(move |op| {
        sink.push(format!(
            "signal:status-changed:{}",
            status_number(op.get_status())
        ))
    });
    let sink = log.clone();
    operation.connect_create_custom_widget(move |_| {
        sink.push("signal:create-custom-widget".to_owned());
        None
    });
    let sink = log.clone();
    operation
        .connect_custom_widget_apply(move |_| sink.push("signal:custom-widget-apply".to_owned()));
    let sink = log.clone();
    operation
        .connect_update_custom_widget(move |_| sink.push("signal:update-custom-widget".to_owned()));
    let sink = log.clone();
    operation.connect_preview(move |_| {
        sink.push("signal:preview".to_owned());
        false
    });
}

fn class_run(
    name: &str,
    handlers: bool,
    paginate_handler: Option<bool>,
    class_done_after: u32,
    action: PrintAction,
) -> String {
    let log = Log::default();
    let class = Rc::new(ProbeClass {
        log: log.clone(),
        paginate_done_after: class_done_after,
        paginate_calls: Cell::new(0),
        raster: raster(),
    });
    let operation = PrintOperation::with_class(class, None);
    operation.set_n_pages(PAGES).unwrap();
    let path = scratch_dir("vfuncs").join(format!("{}.pdf", name.replace(' ', "-")));
    operation
        .set_export_filename(Some(path.to_string_lossy().into_owned()))
        .unwrap();
    if handlers {
        connect_signals(&operation, &log);
    }
    if let Some(done_at_once) = paginate_handler {
        let (sink, calls) = (log.clone(), Cell::new(0));
        operation.connect_paginate(move |_| {
            calls.set(calls.get() + 1);
            sink.push("signal:paginate".to_owned());
            done_at_once || calls.get() >= HANDLER_DONE_AFTER
        });
    }
    log.take();
    let main_loop = MainLoop::new(MainContext::new());
    let result = operation.run(action, None, Some(&main_loop));
    let row = format!("{}|{}", result_number(&result), log.take());
    operation.cancel();
    assert!(
        operation
            .run(PrintAction::Export, None, Some(&main_loop))
            .is_err()
    );
    assert_eq!(
        log.take(),
        "[]",
        "{name}: no class handler runs after the run"
    );
    row
}

#[test]
fn print_operation_class_handlers_run_after_signal_handlers_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PrintOperation class handlers");
    let runs = [
        (
            "class only",
            false,
            None,
            CLASS_DONE_AFTER,
            PrintAction::Export,
        ),
        (
            "class and handlers",
            true,
            Some(true),
            CLASS_DONE_AFTER,
            PrintAction::Export,
        ),
        (
            "handler paginate false",
            false,
            Some(false),
            CLASS_NEVER_DONE,
            PrintAction::Export,
        ),
        (
            "handler paginate true",
            false,
            Some(true),
            CLASS_DONE_LATE,
            PrintAction::Export,
        ),
        (
            "class preview",
            false,
            None,
            CLASS_DONE_AFTER,
            PrintAction::Preview,
        ),
        (
            "class preview with handlers",
            true,
            None,
            CLASS_DONE_AFTER,
            PrintAction::Preview,
        ),
    ];
    for (name, handlers, paginate, class_done, action) in runs {
        let got = class_run(name, handlers, paginate, class_done, action);
        sweep.check(
            name,
            "run",
            got,
            table.want(&format!("run|{name}")).to_owned(),
        );
    }
    sweep.finish();
}

/// A print backend that records every call and finishes at once; nothing is printed.
struct RecordingBackend {
    log: Log,
}

impl PrintBackend for RecordingBackend {
    fn configure(
        &self,
        _: &PrintProperties,
        custom: Option<&OwnedWidget>,
    ) -> Result<Option<PrintSettings>, PrintError> {
        self.log
            .push(format!("backend:configure:{}", custom.is_some()));
        // The dialog selects a printer: GTK updates the custom widget on notify::selected-printer
        // only (V/probes/fake-gtk/printdlg.c, fake-gtk 2026-12-04).
        Ok(custom.map(|_| {
            let mut settings = PrintSettings::new();
            settings.set("printer", Some("Print to File"));
            settings
        }))
    }

    fn add_custom_tab(&self, _: &OwnedWidget, label: &str) -> Result<(), PrintError> {
        self.log.push(format!("backend:custom-tab:{label}"));
        Ok(())
    }

    fn begin(&self, _: &PrintProperties) -> Result<(), PrintError> {
        self.log.push("backend:begin".to_owned());
        Ok(())
    }

    fn page(&self, page: i32, _: &PrintContext) -> Result<(), PrintError> {
        self.log.push(format!("backend:page:{page}"));
        Ok(())
    }

    fn finish(&self) -> Result<PrintStatus, PrintError> {
        self.log.push("backend:finish".to_owned());
        Ok(PrintStatus::Finished)
    }

    fn status(&self) -> Result<PrintStatus, PrintError> {
        Ok(PrintStatus::Finished)
    }

    fn cancel(&self) -> Result<(), PrintError> {
        self.log.push("backend:cancel".to_owned());
        Ok(())
    }
}

#[test]
fn print_dialog_path_creates_updates_and_applies_the_custom_widget() {
    let log = Log::default();
    let class = Rc::new(ProbeClass {
        log: log.clone(),
        paginate_done_after: CLASS_DONE_AFTER,
        paginate_calls: Cell::new(0),
        raster: raster(),
    });
    let backend = Rc::new(RecordingBackend { log: log.clone() });
    let operation = PrintOperation::with_class(class, Some(backend));
    operation.set_n_pages(1).unwrap();
    operation
        .set_custom_tab_label(Some("Extras".to_owned()))
        .unwrap();
    let sink = log.clone();
    operation.connect_create_custom_widget(move |_| {
        sink.push("signal:create-custom-widget".to_owned());
        Some(OwnedWidget::new(Label::new("custom")))
    });
    let sink = log.clone();
    operation
        .connect_update_custom_widget(move |_| sink.push("signal:update-custom-widget".to_owned()));
    let sink = log.clone();
    operation
        .connect_custom_widget_apply(move |_| sink.push("signal:custom-widget-apply".to_owned()));
    let main_loop = MainLoop::new(MainContext::new());
    log.take();
    let result = operation.run(PrintAction::PrintDialog, None, Some(&main_loop));
    assert_eq!(result, Ok(PrintResult::Apply));
    let got = log.take();
    let order = [
        "signal:create-custom-widget",
        "backend:custom-tab:Extras",
        "backend:configure:true",
        "signal:update-custom-widget",
        "class:update-custom-widget",
        "signal:custom-widget-apply",
        "class:custom-widget-apply",
        "class:begin-print",
        "backend:begin",
        "class:draw-page:0",
        "backend:page:0",
        "class:end-print",
        "backend:finish",
        "class:done:1",
    ];
    let mut position = 0;
    for entry in order {
        let found = got[position..].find(entry);
        assert!(found.is_some(), "{entry} missing or out of order in {got}");
        position += found.unwrap() + entry.len();
    }
    assert!(
        !got.contains("class:create-custom-widget"),
        "a handler's widget stops the emission before the class handler: {got}"
    );
    assert_eq!(operation.get_status(), PrintStatus::Finished);

    let plain = PrintOperation::with_class(
        Rc::new(ProbeClass {
            log: log.clone(),
            paginate_done_after: CLASS_DONE_AFTER,
            paginate_calls: Cell::new(0),
            raster: raster(),
        }),
        Some(Rc::new(RecordingBackend { log: log.clone() })),
    );
    plain.set_n_pages(1).unwrap();
    let result = plain.run(PrintAction::Print, None, Some(&main_loop));
    assert_eq!(result, Ok(PrintResult::Apply));
    let got = log.take();
    assert!(
        !got.contains("custom-widget") && got.contains("backend:configure:false"),
        "printing without the dialog asks for no custom widget: {got}"
    );
}
