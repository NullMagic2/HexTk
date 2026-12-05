//! Module: hex_toolkit.tests.verify_gtk.fk.print
//! Purpose: GtkPrintOperation create-custom-widget / update-custom-widget / custom-widget-apply
//! lifecycle through a print dialog answered with OK and with Cancel, against GTK 3.24.
//! Created: 2026-12-04
//! Architecture: probes/printdlg.out from V/probes/fake-gtk/printdlg.c: GTK's print dialog with
//! only the "file" backend ("Print to File" preselected), answered by a timeout. HexTk's dialog
//! is its PrintBackend: configure returns the settings for OK, PrintError::Cancelled for Cancel.
//! GTK destroys the custom widget with the dialog before begin-print, refuses a second run
//! (critical, ERROR) and never updates the widget while the preselected printer stays.

use hex_toolkit::print_settings::PrintSettings;
use hex_toolkit::printing::{
    PrintAction, PrintBackend, PrintContext, PrintError, PrintOperation, PrintOperationClass,
    PrintProperties, PrintResult, PrintStatus,
};
use hex_toolkit::widget::{Label, WidgetChange};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/printdlg.out");
const PRINTER: &str = "Print to File";
const PRINTER_KEY: &str = "printer";

type Log = Rc<RefCell<Vec<String>>>;

/// The print dialog stand-in: OK keeps the preselected printer, or Cancel.
struct Dialog {
    answer_ok: bool,
}

impl PrintBackend for Dialog {
    fn configure(
        &self,
        properties: &PrintProperties,
        _custom: Option<&OwnedWidget>,
    ) -> Result<Option<PrintSettings>, PrintError> {
        if !self.answer_ok {
            return Err(PrintError::Cancelled);
        }
        Ok(properties.print_settings.clone())
    }

    fn begin(&self, _: &PrintProperties) -> Result<(), PrintError> {
        Ok(())
    }

    fn page(&self, _: i32, _: &PrintContext) -> Result<(), PrintError> {
        Ok(())
    }

    fn finish(&self) -> Result<PrintStatus, PrintError> {
        Ok(PrintStatus::Finished)
    }

    fn status(&self) -> Result<PrintStatus, PrintError> {
        Ok(PrintStatus::Finished)
    }

    fn cancel(&self) -> Result<(), PrintError> {
        Ok(())
    }
}

struct Plain;

impl PrintOperationClass for Plain {}

fn result_number(result: &Result<PrintResult, PrintError>) -> i32 {
    match result {
        Ok(PrintResult::Error) | Err(_) => 0,
        Ok(PrintResult::Apply) => 1,
        Ok(PrintResult::Cancel) => 2,
        Ok(PrintResult::InProgress) => 3,
    }
}

fn operation(log: &Log, run: &Rc<RefCell<&'static str>>, answer_ok: bool) -> PrintOperation {
    let dialog = Rc::new(Dialog { answer_ok });
    let operation = PrintOperation::with_class(Rc::new(Plain), Some(dialog));
    let mut settings = PrintSettings::new();
    settings.set(PRINTER_KEY, Some(PRINTER));
    operation.set_print_settings(Some(settings)).unwrap();
    operation
        .set_custom_tab_label(Some("Custom".to_owned()))
        .unwrap();
    let (sink, name) = (log.clone(), run.clone());
    operation.connect_create_custom_widget(move |_| {
        sink.borrow_mut()
            .push(format!("{} create-custom-widget", name.borrow()));
        let label = Label::new("custom");
        let (sink, name) = (sink.clone(), name.clone());
        label
            .widget()
            .connect_changed(move |change| {
                if matches!(change, WidgetChange::Destroyed) {
                    sink.borrow_mut()
                        .push(format!("{} custom widget destroyed", name.borrow()));
                }
            })
            .unwrap();
        Some(OwnedWidget::new(label))
    });
    let (sink, name) = (log.clone(), run.clone());
    operation.connect_update_custom_widget(move |_| {
        sink.borrow_mut()
            .push(format!("{} update-custom-widget", name.borrow()));
    });
    let (sink, name) = (log.clone(), run.clone());
    operation.connect_custom_widget_apply(move |(_, widget)| {
        let alive = !widget.widget_state().is_destroyed();
        sink.borrow_mut().push(format!(
            "{} custom-widget-apply widget=GtkLabel alive={}",
            name.borrow(),
            u8::from(alive)
        ));
    });
    let (sink, name) = (log.clone(), run.clone());
    operation.connect_begin_print(move |event| {
        sink.borrow_mut()
            .push(format!("{} begin-print", name.borrow()));
        event.operation.set_n_pages(1).unwrap();
    });
    let (sink, name) = (log.clone(), run.clone());
    operation.connect_draw_page(move |event| {
        sink.borrow_mut()
            .push(format!("{} draw-page {}", name.borrow(), event.page));
    });
    let (sink, name) = (log.clone(), run.clone());
    operation.connect_done(move |event| {
        sink.borrow_mut().push(format!(
            "{} done {}",
            name.borrow(),
            result_number(&Ok(event.result))
        ));
    });
    operation
}

fn run(operation: &PrintOperation, log: &Log, run: &Rc<RefCell<&'static str>>, name: &'static str) {
    *run.borrow_mut() = name;
    let main_loop = hex_toolkit::context::MainLoop::new(hex_toolkit::context::MainContext::new());
    let result = operation.run(PrintAction::PrintDialog, None, Some(&main_loop));
    log.borrow_mut()
        .push(format!("{name} result|{} -", result_number(&result)));
}

#[test]
fn print_dialog_custom_widget_lives_for_one_dialog_like_gtk() {
    let log: Log = Rc::default();
    let name = Rc::new(RefCell::new(""));
    let ok = operation(&log, &name, true);
    run(&ok, &log, &name, "ok");
    run(&ok, &log, &name, "ok-again");
    drop(ok);
    let cancel = operation(&log, &name, false);
    run(&cancel, &log, &name, "cancel");
    drop(cancel);

    // GTK prints the widget's dialog parent at apply; HexTk's widget has no dialog, so the
    // apply row checks that the widget is still alive there.
    let got = log.take();
    let want: Vec<String> = TABLE
        .lines()
        .filter(|line| !line.contains(" dialog printer=") && !line.starts_with("null-widget"))
        .map(|line| line.replace("widget=GtkLabel parent=1", "widget=GtkLabel alive=1"))
        .collect();
    assert_eq!(got, want);
}
