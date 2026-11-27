//! Module: hex_toolkit.tests.verify_gtk.k12.context
//! Purpose: Check GtkPrintContext inside draw-page of exports in three units: the Pango context's
//! font, resolution and metric hinting, a new layout, the font map, a bound raster target and
//! the size after set_cairo_context at other DPIs; plus the context's own guards.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/context.out (V/probes/gtk-k12/context.c). HexTk has no
//! global font map: the operation hands its explicit text services (the fixture font map) to
//! each context, which is GTK's default-font-map case. Exports record vector fills; GTK's PDF
//! surface is the bound cairo context there (named row below).

use crate::fixture::fixture_font_map;
use crate::gtk_k12_support::{KEY_FIELDS, a4_page_setup, d, flag, scratch_dir};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterSurface};
use hex_toolkit::gdk_desktop::GdkFontHintMetrics;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::printing::{
    PrintAction, PrintContext, PrintCoordinateUnit, PrintError, PrintOperation, PrintTextServices,
};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::text_attributes::TEXT_FONT_SCALE;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/context.out");
const RASTER_SIDE: u32 = 10;
const BOUND_DPI: (f64, f64) = (300.0, 150.0);
const EXPORT_DPI: f64 = 72.0;
/// GTK's export draws into its PDF surface's cairo context; HexTk's export records vector fills
/// and binds no raster target until the application binds one.
const EXPORT_CAIRO: (&str, &str) = ("cairo=1", "cairo=0");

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

fn hint_number(metrics: GdkFontHintMetrics) -> i32 {
    match metrics {
        GdkFontHintMetrics::Default => 0,
        GdkFontHintMetrics::Off => 1,
        GdkFontHintMetrics::On => 2,
    }
}

/// The probe's rows for one draw-page context.
fn rows(unit: &str, context: &PrintContext) -> Vec<(String, String)> {
    let pango = context.create_pango_context().snapshot().unwrap();
    let font = pango.font.clone().unwrap_or_default();
    let font_text = format!(
        "{} {}",
        font.family.unwrap_or_default(),
        font.size / TEXT_FONT_SCALE
    );
    let hint = pango
        .screen_font_options
        .as_ref()
        .map_or(-1, |options| hint_number(options.hint_metrics));
    let mut out = vec![(
        format!("pango_context|{unit}"),
        format!("{font_text}|{}|hint_metrics={hint}", d(pango.resolution)),
    )];
    let layout = context.create_pango_layout();
    let layout_context = layout.context().snapshot().unwrap();
    let layout_font = layout_context.font.clone().unwrap_or_default();
    out.push((
        format!("pango_layout|{unit}"),
        format!(
            "text={}|layout_font=null|context_font={} {}|{}",
            layout.text(),
            layout_font.family.unwrap_or_default(),
            layout_font.size / TEXT_FONT_SCALE,
            d(layout_context.resolution)
        ),
    ));
    out.push((
        format!("state|{unit}"),
        format!(
            "fontmap={}|cairo={}",
            flag(context.get_pango_fontmap().is_some()),
            flag(context.get_cairo_context().is_some())
        ),
    ));
    let (dpi_x, dpi_y) = BOUND_DPI;
    context.set_cairo_context(&raster(), dpi_x, dpi_y).unwrap();
    out.push((
        format!("set_cairo|{unit}"),
        format!(
            "{}/{}/{}/{}",
            d(context.get_width()),
            d(context.get_height()),
            d(context.get_dpi_x()),
            d(context.get_dpi_y())
        ),
    ));
    out
}

#[test]
fn print_context_text_and_cairo_state_in_draw_page_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("PrintContext in draw-page");
    let directory = scratch_dir("context");
    let units = [
        ("pixel", PrintCoordinateUnit::Pixels),
        ("points", PrintCoordinateUnit::Points),
        ("mm", PrintCoordinateUnit::Millimeters),
    ];
    for (name, unit) in units {
        let operation = PrintOperation::new();
        operation.set_n_pages(1).unwrap();
        operation.set_unit(unit).unwrap();
        operation.set_text_services(PrintTextServices {
            font_map: Some(fixture_font_map()),
            render: None,
        });
        let path = directory.join(format!("context-{name}.pdf"));
        operation
            .set_export_filename(Some(path.to_string_lossy().into_owned()))
            .unwrap();
        let collected: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
        let sink = collected.clone();
        operation.connect_draw_page(move |event| {
            if event.page == 0 {
                sink.borrow_mut().extend(rows(name, &event.context));
            }
        });
        let main_loop = MainLoop::new(MainContext::new());
        operation
            .run(PrintAction::Export, None, Some(&main_loop))
            .unwrap();
        let collected = collected.borrow();
        assert_eq!(collected.len(), 4, "{name}: one draw-page context");
        for (key, got) in collected.iter() {
            let mut want = table.want(key).to_owned();
            if key.starts_with("state|") {
                want = want.replace(EXPORT_CAIRO.0, EXPORT_CAIRO.1);
            }
            sweep.check(key, "draw-page", got.clone(), want);
        }
    }
    sweep.finish();
}

#[test]
fn print_context_guards_refuse_bad_values_and_sealed_pages() {
    let setup = a4_page_setup();
    let refused =
        |result: Result<PrintContext, PrintError>| matches!(result, Err(PrintError::InvalidValue));
    let unit = PrintCoordinateUnit::Points;
    assert!(refused(PrintContext::new(
        setup.clone(),
        unit,
        false,
        [0.0, EXPORT_DPI],
        None
    )));
    assert!(refused(PrintContext::new(
        setup.clone(),
        unit,
        false,
        [f64::NAN, EXPORT_DPI],
        None
    )));
    assert!(refused(PrintContext::new(
        setup.clone(),
        unit,
        false,
        [EXPORT_DPI; 2],
        Some([-1.0, 0.0, 0.0, 0.0])
    )));
    let mut huge = setup.clone();
    huge.set_left_margin(1000.0, hex_toolkit::print_settings::PrintUnit::Millimeters);
    assert!(
        refused(PrintContext::new(
            huge.clone(),
            unit,
            false,
            [EXPORT_DPI; 2],
            None
        )),
        "no drawable width"
    );
    assert!(
        PrintContext::new(huge, unit, true, [EXPORT_DPI; 2], None).is_ok(),
        "full page ignores margins"
    );
    let context = PrintContext::new(setup.clone(), unit, false, [EXPORT_DPI; 2], None).unwrap();
    assert!(matches!(
        context.set_cairo_context(&raster(), 0.0, EXPORT_DPI),
        Err(PrintError::InvalidValue)
    ));
    assert_eq!(
        d(context.get_dpi_x()),
        d(EXPORT_DPI),
        "a refused bind keeps the DPI"
    );
    assert!(
        context.get_cairo_context().is_none(),
        "a refused bind binds nothing"
    );
    let target = raster();
    context
        .set_cairo_context(&target, EXPORT_DPI, EXPORT_DPI)
        .unwrap();
    assert!(context.get_cairo_context().is_some());
    let mut landscape = setup;
    landscape.set_orientation(hex_toolkit::print_settings::PageOrientation::Landscape);
    context.set_page_setup(landscape).unwrap();
    assert!(
        context.get_width() > context.get_height(),
        "a new page setup applies to the size"
    );
}
