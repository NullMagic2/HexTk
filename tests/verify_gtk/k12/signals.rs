//! Module: hex_toolkit.tests.verify_gtk.k12.signals
//! Purpose: Sweep GtkPrintOperation and GtkPrintOperationPreview signals over one 3-page run:
//! a handler that disconnects itself on its first call, a counting handler that connects a
//! third handler mid-emission (which waits for the next emission), the paginate first-wins
//! rule, custom-widget signals silent in export, and no emission after the run.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/signals.out (V/probes/gtk-k12/signals.c). Exports go to
//! the runner's scratch directory; previews are claimed by a handler that renders every page.

use crate::gtk_k12_support::{KEY_FIELDS, result_number, scratch_dir};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterSurface};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::printing::{PrintAction, PrintOperation};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::signal::HandlerId;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/signals.out");
const PAGES: i32 = 3;
const RASTER_SIDE: u32 = 20;
const PREVIEW_DPI: f64 = 72.0;
const OPERATION_SIGNALS: [&str; 10] = [
    "begin-print",
    "request-page-setup",
    "draw-page",
    "end-print",
    "done",
    "status-changed",
    "paginate",
    "create-custom-widget",
    "custom-widget-apply",
    "update-custom-widget",
];
const PREVIEW_SIGNALS: [&str; 2] = ["ready", "got-page-size"];

#[derive(Default)]
struct Counts {
    own: Cell<u32>,
    all: Cell<u32>,
    late: Cell<u32>,
    own_id: Cell<Option<HandlerId>>,
}

/// Connects a handler for the named signal; boolean signals return the given answer.
fn connect(op: &PrintOperation, name: &str, answer: bool, run: Rc<dyn Fn()>) -> HandlerId {
    let preview = op.preview();
    match name {
        "begin-print" => op.connect_begin_print(move |_| run()),
        "request-page-setup" => op.connect_request_page_setup(move |_| run()),
        "draw-page" => op.connect_draw_page(move |_| run()),
        "end-print" => op.connect_end_print(move |_| run()),
        "done" => op.connect_done(move |_| run()),
        "status-changed" => op.connect_status_changed(move |_| run()),
        "paginate" => op.connect_paginate(move |_| {
            run();
            answer
        }),
        "create-custom-widget" => op.connect_create_custom_widget(move |_| {
            run();
            None
        }),
        "custom-widget-apply" => op.connect_custom_widget_apply(move |_| run()),
        "update-custom-widget" => op.connect_update_custom_widget(move |_| run()),
        "ready" => preview.connect_ready(move |_| run()),
        "got-page-size" => preview.connect_got_page_size(move |_| run()),
        other => panic!("unknown signal {other}"),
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

/// The probe's sweep of one signal: (run row, after-run row).
fn sweep_signal(name: &str, action: PrintAction) -> (String, String) {
    let op = PrintOperation::new();
    op.set_n_pages(PAGES).unwrap();
    let path = scratch_dir("signals").join(format!("signal-{name}.pdf"));
    op.set_export_filename(Some(path.to_string_lossy().into_owned()))
        .unwrap();
    if action == PrintAction::Preview {
        let target = raster();
        op.connect_preview(move |event| {
            event
                .context
                .set_cairo_context(&target, PREVIEW_DPI, PREVIEW_DPI)
                .unwrap();
            true
        });
        op.preview().connect_ready(|event| {
            for page in 0..PAGES {
                let _ = event.preview.render_page(page);
            }
            let _ = event.preview.end_preview();
        });
    }
    let counts = Rc::new(Counts::default());
    let (state, handle) = (counts.clone(), op.clone());
    let own = connect(
        &op,
        name,
        false,
        Rc::new(move || {
            state.own.set(state.own.get() + 1);
            if let Some(id) = state.own_id.take() {
                handle.disconnect(id);
            }
        }),
    );
    counts.own_id.set(Some(own));
    let (state, handle, signal) = (counts.clone(), op.clone(), name.to_owned());
    connect(
        &op,
        name,
        true,
        Rc::new(move || {
            state.all.set(state.all.get() + 1);
            if state.all.get() == 1 {
                let late = state.clone();
                connect(
                    &handle,
                    &signal,
                    true,
                    Rc::new(move || late.late.set(late.late.get() + 1)),
                );
            }
        }),
    );
    let main_loop = MainLoop::new(MainContext::new());
    let result = op.run(action, None, Some(&main_loop));
    let run = format!(
        "{}|self={}|all={}|late={}",
        result_number(&result),
        counts.own.get(),
        counts.all.get(),
        counts.late.get()
    );
    let before = counts.all.get() + counts.late.get();
    op.cancel();
    let again = op.run(PrintAction::Export, None, Some(&main_loop));
    assert!(
        again.is_err(),
        "{name}: a finished operation refuses a second run"
    );
    let after = format!("new={}", counts.all.get() + counts.late.get() - before);
    (run, after)
}

#[test]
fn print_operation_signals_disconnect_add_and_retire_like_gobject() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("PrintOperation signal sweep");
    let signals = OPERATION_SIGNALS
        .iter()
        .map(|name| (*name, PrintAction::Export))
        .chain(
            PREVIEW_SIGNALS
                .iter()
                .map(|name| (*name, PrintAction::Preview)),
        );
    for (name, action) in signals {
        let (run, after) = sweep_signal(name, action);
        sweep.check(
            name,
            "run",
            run,
            table.want(&format!("{name}|run")).to_owned(),
        );
        sweep.check(
            name,
            "after run",
            after,
            table.want(&format!("{name}|after run")).to_owned(),
        );
    }
    sweep.finish();
}
