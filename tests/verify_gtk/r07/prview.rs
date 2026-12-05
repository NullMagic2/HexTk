//! Module: hex_toolkit.tests.verify_gtk.r07.prview
//! Purpose: Check the GtkPrintOperationPreview vfuncs, GtkPrintContext and the preview signal
//! against GTK 3.24 through application previews: out-of-range pages, end before rendering,
//! per-page setups, odd DPIs, the preview and its context after end_preview, after the run and
//! after the operation is gone, a second run, and preview handlers that disconnect, cancel or
//! connect during the emission.
//! Created: 2026-11-28
//! Architecture: probes/prview.out (V/probes/gtk2-r07/prview.c, a GtkPrintOperation subclass
//! re-implementing the preview interface). A Rust PrintOperationPreviewClass logs each vfunc
//! and chains to the defaults. Every run claims the preview, so no previewer is ever launched.

use crate::gtk_k12_support::{d, orientation_number, result_number, status_number};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterSurface};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::print_settings::{PageOrientation, PaperSize};
use hex_toolkit::printing::{
    PrintAction, PrintContext, PrintError, PrintOperation, PrintOperationPreview,
    PrintOperationPreviewClass, PrintPreviewPageSizeEvent, PrintPreviewReadyEvent,
    PrintPreviewRender,
};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::signal::HandlerId;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/prview.out");
const KEY_FIELDS: usize = 2;
const PAGES: i32 = 3;
const SURFACE_SIDE: u32 = 50;
const PREVIEW_DPI: (f64, f64) = (72.0, 72.0);
const ODD_DPI: (f64, f64) = (300.0, 0.5);
const REBOUND_DPI: (f64, f64) = (144.0, 288.0);
const OUT_OF_RANGE: [i32; 4] = [-5, -1, 3, i32::MAX];
/// GTK makes Pango objects from a context with no cairo context bound (pango_cairo_update_context
/// criticals, resolution -nan); HexTk's unbound context answers with its 72 DPI default.
const GTK_UNBOUND: &str = "unbound:pango=-nan/layout=-nan/text=";
const HEX_UNBOUND: &str = "unbound:pango=72.000000/layout=72.000000/text=";
/// GTK's end_preview after the run emits end-print and done again (no guard); HexTk's preview
/// has ended and the call is a no-op, as in gtk-k12.
const AFTER_END: (&str, &str) = ("vf:end_preview,end-print,done:1:7", "vf:end_preview");

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut()).join(",")
    }
}

/// The C ProbeOp's preview interface: logs every vfunc, chains render/end/is_selected.
struct Recorder(Log);

impl PrintOperationPreviewClass for Recorder {
    fn ready(&self, _event: &PrintPreviewReadyEvent) -> Result<(), PrintError> {
        self.0.push("vf:ready".to_owned());
        Ok(())
    }

    fn got_page_size(&self, event: &PrintPreviewPageSizeEvent) -> Result<(), PrintError> {
        self.0.push(format!(
            "vf:got_page_size:{}:{}",
            orientation_number(event.setup.get_orientation()),
            event.setup.get_paper_size().name()
        ));
        Ok(())
    }

    fn render_page(
        &self,
        preview: &PrintOperationPreview,
        page: i32,
    ) -> Result<PrintPreviewRender, PrintError> {
        self.0.push(format!("vf:render_page:{page}"));
        preview.render_page_default(page)
    }

    fn is_selected(&self, preview: &PrintOperationPreview, page: i32) -> Result<bool, PrintError> {
        let selected = preview.is_selected_default(page);
        let shown = selected.as_ref().map_or(0, |value| u8::from(*value));
        self.0.push(format!("vf:is_selected:{page}={shown}"));
        selected
    }

    fn end_preview(&self, preview: &PrintOperationPreview) -> Result<(), PrintError> {
        self.0.push("vf:end_preview".to_owned());
        preview.end_preview_default()
    }
}

fn raster() -> GdkRasterContext {
    let surface = GdkRasterSurface::allocate(
        PixelDimensions::new(SURFACE_SIDE, SURFACE_SIDE).unwrap(),
        ScaleFactor::new(1, 1).unwrap(),
        RgbProfile::Srgb,
        GdkRasterContent::ColorAlpha,
    )
    .unwrap();
    GdkRasterContext::new(&surface).unwrap()
}

fn pango_rows(context: &PrintContext, place: &str) -> String {
    let pango = context.create_pango_context().snapshot().unwrap();
    let layout = context.create_pango_layout();
    let layout_context = layout.context().snapshot().unwrap();
    format!(
        "{place}:pango={}/layout={}/text={}",
        d(pango.resolution),
        d(layout_context.resolution),
        layout.text()
    )
}

/// One preview run of the probe's run(mode): the operation, its log and the kept context.
struct Run {
    operation: PrintOperation,
    log: Log,
    kept: Rc<RefCell<Option<PrintContext>>>,
    previews: Rc<Cell<u32>>,
}

fn wire(mode: &'static str, dpi: (f64, f64)) -> Run {
    let operation = PrintOperation::new();
    operation.set_n_pages(PAGES).unwrap();
    let log = Log::default();
    operation
        .preview()
        .set_class(Rc::new(Recorder(log.clone())))
        .unwrap();
    operation.connect_request_page_setup(move |event| {
        if mode != "sizes" {
            return;
        }
        let mut setup = event.context.get_page_setup();
        if event.page == 1 {
            setup.set_orientation(PageOrientation::Landscape);
        }
        if event.page == 2 {
            setup.set_paper_size(&PaperSize::new(Some("na_letter")));
        }
        event.context.set_page_setup(setup).unwrap();
    });
    let sink = log.clone();
    operation.connect_draw_page(move |event| {
        sink.push(format!(
            "draw-page:{}:{}/{}",
            event.page,
            d(event.context.get_width()),
            d(event.context.get_dpi_y())
        ))
    });
    let sink = log.clone();
    operation.connect_end_print(move |_| sink.push("end-print".to_owned()));
    let sink = log.clone();
    operation.connect_done(move |event| {
        sink.push(format!(
            "done:{}:{}",
            result_number(&Ok(event.result)),
            status_number(event.operation.get_status())
        ))
    });
    let preview = operation.preview();
    let sink = log.clone();
    preview.connect_got_page_size(move |_| sink.push("got-page-size".to_owned()));
    let sink = log.clone();
    preview.connect_ready(move |event| on_ready(mode, event, &sink));
    let kept = Rc::new(RefCell::new(None));
    let previews = Rc::new(Cell::new(0));
    if mode == "connect during emission" {
        let sink = log.clone();
        operation.connect_preview(move |event| {
            sink.push("connector".to_owned());
            let late = sink.clone();
            event.operation.connect_preview(move |_| {
                late.push("late-preview".to_owned());
                true
            });
            false
        });
    }
    let own_id: Rc<Cell<Option<HandlerId>>> = Rc::new(Cell::new(None));
    let (sink, keep, count, id) = (log.clone(), kept.clone(), previews.clone(), own_id.clone());
    let target = raster();
    let handler = operation.connect_preview(move |event| {
        count.set(count.get() + 1);
        sink.push("preview".to_owned());
        if mode == "dpi" {
            sink.push(pango_rows(&event.context, "unbound"));
        }
        event
            .context
            .set_cairo_context(&target, dpi.0, dpi.1)
            .unwrap();
        if mode == "after run" {
            *keep.borrow_mut() = Some(event.context.clone());
        }
        if mode == "self disconnect" {
            if let Some(id) = id.get() {
                event.operation.disconnect(id);
            }
        }
        if mode == "cancel in preview" {
            sink.push("cancel".to_owned());
            event.operation.cancel();
        }
        true
    });
    own_id.set(Some(handler));
    Run {
        operation,
        log,
        kept,
        previews,
    }
}

fn on_ready(mode: &str, event: &PrintPreviewReadyEvent, sink: &Log) {
    let preview = &event.preview;
    sink.push("ready".to_owned());
    if mode == "bounds" {
        for page in OUT_OF_RANGE {
            let _ = preview.is_selected(page);
        }
        sink.push("end_preview".to_owned());
        let _ = preview.end_preview();
        return;
    }
    if mode == "dpi" {
        let context = &event.context;
        sink.push(format!(
            "context:{}/{}/{}/{}",
            d(context.get_width()),
            d(context.get_height()),
            d(context.get_dpi_x()),
            d(context.get_dpi_y())
        ));
        sink.push(pango_rows(context, "ready"));
    }
    for page in 0..PAGES {
        if preview.is_selected(page).unwrap_or(false) {
            let _ = preview.render_page(page);
        }
    }
    sink.push("end_preview".to_owned());
    let _ = preview.end_preview();
}

fn run_preview(run: &Run) -> String {
    let main_loop = MainLoop::new(MainContext::new());
    let result = run
        .operation
        .run(PrintAction::Preview, None, Some(&main_loop));
    run.log.push(format!("run={}", result_number(&result)));
    run.log.take()
}

#[test]
fn preview_vfuncs_take_edge_pages_setups_and_dpis_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("preview vfuncs at their limits");
    for (mode, dpi) in [
        ("normal", PREVIEW_DPI),
        ("bounds", PREVIEW_DPI),
        ("sizes", PREVIEW_DPI),
        ("dpi", ODD_DPI),
    ] {
        let run = wire(mode, dpi);
        let got = run_preview(&run);
        let want = table
            .want(&format!("run|{mode}"))
            .replace(GTK_UNBOUND, HEX_UNBOUND);
        sweep.check(mode, "run", got, want);
        if mode == "normal" {
            let settings = if run.operation.get_print_settings().is_some() {
                "set"
            } else {
                "null"
            };
            sweep.check(
                mode,
                "settings",
                settings,
                table.want("after|normal settings"),
            );
        }
    }
    sweep.finish();
}

#[test]
fn preview_vfuncs_and_context_after_the_run_and_a_second_run_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("preview vfuncs and context lifecycle");
    let run = wire("after run", PREVIEW_DPI);
    let got = run_preview(&run);
    sweep.check(
        "after run",
        "run",
        got.as_str(),
        table.want("run|after run"),
    );
    let preview = run.operation.preview();
    let selected = preview.is_selected(0).map_or(0, u8::from);
    run.log.push(format!("selected:{selected}"));
    let got = run.log.take();
    sweep.check(
        "after",
        "is_selected",
        got.as_str(),
        table.want("after|is_selected"),
    );
    let _ = preview.end_preview();
    let got = run.log.take();
    assert_eq!(
        table.want("after|end_preview"),
        AFTER_END.0,
        "GTK's row as recorded"
    );
    sweep.check("after", "end_preview", got.as_str(), AFTER_END.1);
    let kept = run
        .kept
        .borrow()
        .clone()
        .expect("the preview context was kept");
    let state = |context: &PrintContext| {
        format!(
            "dpi={}/{} cairo={}",
            d(context.get_dpi_x()),
            d(context.get_dpi_y()),
            u8::from(context.get_cairo_context().is_some())
        )
    };
    let got = format!("{},{}", state(&kept), pango_rows(&kept, "kept"));
    sweep.check(
        "after",
        "context",
        got.as_str(),
        table.want("after|context"),
    );
    let Run { operation, log, .. } = run;
    drop(operation);
    drop(preview);
    assert!(
        log.take().is_empty(),
        "nothing is emitted when the operation goes"
    );
    let before = format!("{},{}", state(&kept), pango_rows(&kept, "orphan"));
    let rebound = kept.set_cairo_context(&raster(), REBOUND_DPI.0, REBOUND_DPI.1);
    let got = format!(
        "{before},rebound={}/{}/{}",
        d(kept.get_dpi_y()),
        d(kept.get_width()),
        d(kept.get_height())
    );
    assert!(rebound.is_ok(), "an orphaned context takes a new target");
    sweep.check(
        "after",
        "orphan context",
        got.as_str(),
        table.want("after|orphan context"),
    );

    let run = wire("second run", PREVIEW_DPI);
    let got = run_preview(&run);
    sweep.check(
        "second run",
        "run",
        got.as_str(),
        table.want("run|second run"),
    );
    let main_loop = MainLoop::new(MainContext::new());
    let result = run
        .operation
        .run(PrintAction::Preview, None, Some(&main_loop));
    run.log.push(format!(
        "run={} previews={}",
        result_number(&result),
        run.previews.get()
    ));
    let got = run.log.take();
    sweep.check(
        "second run",
        "again",
        got.as_str(),
        table.want("run|second run again"),
    );
    sweep.finish();
}

#[test]
fn preview_handlers_disconnecting_cancelling_and_connecting_mid_emission_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("preview signal reentrancy");
    for mode in [
        "self disconnect",
        "cancel in preview",
        "connect during emission",
    ] {
        let run = wire(mode, PREVIEW_DPI);
        let got = run_preview(&run);
        sweep.check(
            mode,
            "run",
            got.as_str(),
            table.want(&format!("run|{mode}")),
        );
        if mode == "self disconnect" {
            let got = format!("previews={}", run.previews.get());
            sweep.check(
                mode,
                "after",
                got.as_str(),
                table.want("after|self disconnect"),
            );
        }
    }
    sweep.finish();
}
