//! Module: hex_toolkit.tests.verify_smoke.s01.cells
//! Purpose: Smoke CellRenderer, CellRendererAccel, CellLayout, CellArea, CellAreaBox,
//! CellAreaContext, CellEditable and CellView.
//! Created: 2026-11-13
//! Architecture: Renderers are plain objects whose property notifications come from their
//! changed signal; areas pack text renderers, and CellView runs the offscreen host lifecycle.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::cell_area::{
    CellAreaBox, CellAreaContext, CellAreaProperty, CellPackType, CellPackingProperty,
    CellPackingValue, CellView, CellViewProperty, CellViewValue,
};
use hex_toolkit::cell_renderer::{
    CellActivation, CellEditable, CellLayout, CellPaint, CellRenderContext, CellRenderer,
    CellRendererAccel, CellRendererClass, CellRendererError, CellRendererMode, CellRendererText,
    CellValue,
};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::entry::Entry;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const KEY_A: u32 = 0x61;
const DEFAULT_ALIGNMENT: f32 = 0.5;
const FIXED_SIZE: (i32, i32) = (10, 20);
const PADDING: (i32, i32) = (3, 4);
const AREA_SPACING: i32 = 4;
const PUSHED_WIDTH: (i32, i32) = (10, 20);
const ALLOCATION: (i32, i32) = (30, 40);
const EDIT_PATH: &str = "0:1";
const INVALID_ACCEL_MODE: i32 = 5;

/// A renderer class with every GtkCellRenderer default; it paints nothing.
struct PlainClass;

impl CellRendererClass for PlainClass {
    fn render(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        _activation: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        Ok(CellPaint::from_fills(Vec::new()))
    }
}

fn renderer_log(renderer: &CellRenderer) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    renderer.connect_changed(move |change| {
        for name in &change.properties {
            sink.push(name);
        }
    });
    log
}

fn text_renderer() -> CellRenderer {
    CellRendererText::new().renderer()
}

#[test]
fn cell_renderer_defaults_and_round_trips() {
    let renderer = CellRenderer::new(Rc::new(PlainClass));
    assert_eq!(
        renderer.get_alignment(),
        (DEFAULT_ALIGNMENT, DEFAULT_ALIGNMENT)
    );
    assert_eq!(renderer.get_padding(), (0, 0));
    assert_eq!(renderer.get_fixed_size(), (-1, -1));
    assert!(renderer.get_visible());
    assert!(renderer.get_sensitive());
    assert!(!renderer.is_activatable());
    for (name, value) in [
        ("mode", CellValue::Mode(CellRendererMode::Inert)),
        ("is-expander", CellValue::Bool(false)),
        ("is-expanded", CellValue::Bool(false)),
        ("editing", CellValue::Bool(false)),
        ("cell-background-set", CellValue::Bool(false)),
        ("xpad", CellValue::U32(0)),
        ("width", CellValue::I32(-1)),
    ] {
        assert_eq!(renderer.get_property(name).unwrap(), value, "{name}");
    }
    assert!(
        renderer.get_property("cell-background").is_err(),
        "write-only"
    );
    assert!(renderer.get_property("no-such-property").is_err());

    let log = renderer_log(&renderer);
    for _ in 0..2 {
        renderer.set_alignment(0.0, 1.0).unwrap();
        renderer.set_padding(PADDING.0, PADDING.1).unwrap();
        renderer.set_fixed_size(FIXED_SIZE.0, FIXED_SIZE.1).unwrap();
        renderer.set_visible(false).unwrap();
        renderer.set_sensitive(false).unwrap();
    }
    for name in [
        "xalign",
        "yalign",
        "xpad",
        "ypad",
        "width",
        "height",
        "visible",
        "sensitive",
    ] {
        assert_eq!(log.count(name), 1, "{name}");
    }
    assert_eq!(renderer.get_alignment(), (0.0, 1.0));
    assert_eq!(renderer.get_padding(), (3, 4));
    assert_eq!(renderer.get_fixed_size(), FIXED_SIZE);
    assert!(!renderer.get_visible() && !renderer.get_sensitive());

    assert!(renderer.set_alignment(2.0, 0.0).is_err());
    assert!(renderer.set_padding(-1, 0).is_err());
    assert!(renderer.set_fixed_size(-2, 0).is_err());
    assert_eq!(renderer.get_alignment(), (0.0, 1.0));

    renderer.set_visible(true).unwrap();
    renderer
        .set_property("mode", CellValue::Mode(CellRendererMode::Activatable))
        .unwrap();
    assert!(renderer.is_activatable());
    assert_eq!(log.count("mode"), 1);
}

#[test]
fn cell_renderer_accel_defaults_and_round_trip() {
    let accel = CellRendererAccel::new();
    let renderer = accel.renderer();
    for (name, value) in [
        ("accel-key", CellValue::U32(0)),
        ("accel-mods", CellValue::U32(0)),
        ("keycode", CellValue::U32(0)),
        ("accel-mode", CellValue::I32(0)),
        ("text", CellValue::String(Some("Disabled".to_owned()))),
    ] {
        assert_eq!(renderer.get_property(name).unwrap(), value, "{name}");
    }
    assert_eq!(accel.snapshot().keyval, 0);

    let log = renderer_log(&renderer);
    renderer
        .set_property("accel-key", CellValue::U32(KEY_A))
        .unwrap();
    renderer
        .set_property("accel-key", CellValue::U32(KEY_A))
        .unwrap();
    assert_eq!(log.count("accel-key"), 1);
    assert!(log.count("text") >= 1, "the caption follows the key");
    assert_eq!(accel.snapshot().keyval, KEY_A);
    assert_ne!(
        renderer.get_property("text").unwrap(),
        CellValue::String(Some("Disabled".to_owned()))
    );
    renderer
        .set_property("accel-mode", CellValue::I32(1))
        .unwrap();
    assert_eq!(
        renderer.get_property("accel-mode").unwrap(),
        CellValue::I32(1)
    );
    assert!(
        renderer
            .set_property("accel-mode", CellValue::I32(INVALID_ACCEL_MODE))
            .is_err()
    );
}

#[test]
fn cell_layout_packs_reorders_and_clears() {
    let layout = CellLayout::new();
    assert!(layout.get_area().is_none());
    let first = text_renderer();
    let second = text_renderer();
    layout.pack_start(&first, true).unwrap();
    layout.pack_end(&second, false).unwrap();
    assert!(
        layout.pack_start(&first, false).is_err(),
        "a renderer packs once"
    );
    let ids: Vec<_> = layout.get_cells().iter().map(CellRenderer::id).collect();
    assert_eq!(ids, [first.id(), second.id()]);
    layout.reorder(&second, 0).unwrap();
    let ids: Vec<_> = layout.get_cells().iter().map(CellRenderer::id).collect();
    assert_eq!(ids, [second.id(), first.id()]);
    // GtkCellAreaBox's reorder appends past the end (g_list_insert; gtk-k06 cell_layout.c).
    layout.reorder(&second, 2).unwrap();
    let ids: Vec<_> = layout.get_cells().iter().map(CellRenderer::id).collect();
    assert_eq!(ids, [first.id(), second.id()]);

    layout.add_attribute(&first, "text", 0).unwrap();
    assert!(layout.add_attribute(&first, "no-such-property", 0).is_err());
    layout.clear_attributes(&first).unwrap();
    layout.clear().unwrap();
    assert!(layout.get_cells().is_empty());
}

#[test]
fn cell_area_box_packing_spacing_and_focus() {
    let boxed = CellAreaBox::new().unwrap();
    let area = boxed.area();
    assert_eq!(boxed.get_spacing(), 0);
    let changes = NameLog::default();
    let sink = changes.clone();
    area.connect_changed(move |change| {
        for property in &change.properties {
            let name = match property {
                CellAreaProperty::Spacing => "spacing",
                CellAreaProperty::FocusCell => "focus-cell",
                _ => "other",
            };
            sink.push(name);
        }
    });
    boxed.set_spacing(AREA_SPACING);
    boxed.set_spacing(AREA_SPACING);
    assert_eq!(boxed.get_spacing(), AREA_SPACING);
    assert_eq!(changes.count("spacing"), 1);

    let first = text_renderer();
    let second = text_renderer();
    let third = text_renderer();
    boxed.pack_start(&first, true, false, true).unwrap();
    boxed.pack_end(&second, false, true, false).unwrap();
    area.add(&third).unwrap();
    assert!(area.has_renderer(&first) && area.has_renderer(&second));
    assert_eq!(
        area.cell_get_property(&first, CellPackingProperty::Expand)
            .unwrap(),
        CellPackingValue::Bool(true)
    );
    assert_eq!(
        area.cell_get_property_named(&second, "pack-type").unwrap(),
        CellPackingValue::PackType(CellPackType::End)
    );
    area.cell_set_property_named(&first, "fixed_size", CellPackingValue::Bool(false))
        .unwrap();
    assert_eq!(
        area.cell_get_property(&first, CellPackingProperty::FixedSize)
            .unwrap(),
        CellPackingValue::Bool(false)
    );
    assert!(area.cell_get_property_named(&first, "bogus").is_err());
    let mut visited = 0;
    area.foreach(|_| {
        visited += 1;
        false
    });
    assert_eq!(visited, 3);

    area.attribute_connect(&first, "text", 0).unwrap();
    assert_eq!(area.attribute_get_column(&first, "text").unwrap(), Some(0));
    assert!(area.attribute_connect(&first, "text", 1).is_err());
    area.attribute_disconnect(&first, "text").unwrap();
    assert_eq!(area.attribute_get_column(&first, "text").unwrap(), None);

    assert!(area.get_focus_cell().is_none());
    assert!(area.get_edited_cell().is_none());
    assert!(area.get_edit_widget().is_none());
    area.set_focus_cell(Some(&first));
    area.set_focus_cell(Some(&first));
    assert_eq!(
        area.get_focus_cell().map(|cell| cell.id()),
        Some(first.id())
    );
    assert_eq!(changes.count("focus-cell"), 1);
    area.add_focus_sibling(&first, &third).unwrap();
    assert!(area.add_focus_sibling(&first, &first).is_err());
    assert!(area.is_focus_sibling(&first, &third));
    assert_eq!(area.get_focus_siblings(&first).len(), 1);
    assert_eq!(
        area.get_focus_from_sibling(&third).map(|cell| cell.id()),
        Some(first.id())
    );
    area.remove_focus_sibling(&first, &third).unwrap();
    assert!(!area.is_focus_sibling(&first, &third));

    area.remove(&second).unwrap();
    assert!(!area.has_renderer(&second));
    assert!(area.remove(&second).is_err());
    assert!(!area.is_activatable());
}

#[test]
fn cell_area_context_requests_and_reset() {
    let area = CellAreaBox::new().unwrap().area();
    let context = area.create_context();
    assert!(context.get_area() == area);
    assert_eq!(context.get_preferred_width(), (0, 0));
    assert_eq!(context.get_preferred_height(), (0, 0));
    assert_eq!(context.get_allocation(), (0, 0));
    let changes = Rc::new(Cell::new(0));
    let counter = changes.clone();
    context.connect_changed(move |_| counter.set(counter.get() + 1));
    context.push_preferred_width(PUSHED_WIDTH.0, PUSHED_WIDTH.1);
    context.push_preferred_width(PUSHED_WIDTH.0, PUSHED_WIDTH.1);
    assert_eq!(context.get_preferred_width(), PUSHED_WIDTH);
    assert_eq!(changes.get(), 1, "an unchanged request stays quiet");
    context.push_preferred_height(1, 2);
    context.allocate(ALLOCATION.0, ALLOCATION.1);
    assert_eq!(context.get_allocation(), ALLOCATION);
    context.reset();
    assert_eq!(context.get_preferred_width(), (0, 0));
    assert_eq!(context.get_allocation(), (0, 0));
    let standalone = CellAreaContext::new(&area);
    assert!(standalone.get_area() == area);
    assert!(area.copy_context(&context).is_ok());
}

#[test]
fn cell_editable_editing_signals() {
    on_scenario_stack(|| {
        let editor = CellEditable::new(Entry::new("value").unwrap(), EDIT_PATH);
        assert_eq!(editor.path(), EDIT_PATH);
        assert!(!editor.editing_canceled());
        let done = Rc::new(Cell::new(0));
        let removed = Rc::new(Cell::new(0));
        let counter = done.clone();
        editor.connect_editing_done(move |_| counter.set(counter.get() + 1));
        let counter = removed.clone();
        editor.connect_remove_widget(move |_| counter.set(counter.get() + 1));
        editor.start_editing().unwrap();
        editor.set_editing_canceled(true);
        assert!(editor.editing_canceled());
        editor.editing_done();
        editor.remove_widget();
        assert_eq!(done.get(), 1);
        assert_eq!(removed.get(), 1);
        assert_eq!(editor.entry().get_text().unwrap(), "value");
    });
}

#[test]
fn cell_view_constructors_properties_and_lifecycle() {
    on_scenario_stack(|| {
        let view = CellView::new().unwrap();
        assert!(view.get_model().is_none());
        assert!(!view.get_draw_sensitive());
        assert!(!view.get_fit_model());
        assert!(matches!(
            view.get_property("background-set").unwrap(),
            CellViewValue::Bool(false)
        ));
        assert!(view.get_displayed_row().unwrap().is_none());
        assert!(view.set_displayed_row(None).is_err(), "a model is required");
        assert!(
            view.set_property("cell-area", CellViewValue::Bool(true))
                .is_err()
        );

        let changes = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = changes.clone();
        view.connect_changed(move |change| sink.borrow_mut().extend(change.properties.clone()));
        for _ in 0..2 {
            view.set_draw_sensitive(true).unwrap();
            view.set_fit_model(true).unwrap();
        }
        assert!(view.get_draw_sensitive() && view.get_fit_model());
        let count = |property: CellViewProperty| {
            changes
                .borrow()
                .iter()
                .filter(|seen| **seen == property)
                .count()
        };
        assert_eq!(count(CellViewProperty::DrawSensitive), 1);
        assert_eq!(count(CellViewProperty::FitModel), 1);
        view.set_background_rgba(Some(GdkRgba::new(1.0, 0.0, 0.0, 1.0)))
            .unwrap();
        assert!(matches!(
            view.get_property("background-set").unwrap(),
            CellViewValue::Bool(true)
        ));

        let area = CellAreaBox::new().unwrap().area();
        let context = area.create_context();
        let shared = CellView::new_with_context(&area, &context).unwrap();
        assert!(shared.area() == area);
        assert!(shared.context() == context);
        assert!(CellView::new_with_markup("<b>bold</b>").is_ok());
        assert!(CellView::new_with_pixbuf(None).is_ok());

        let text = CellView::new_with_text("cell").unwrap();
        assert_eq!(text.area().layout().get_cells().len(), 1);
        view.widget().destroy();
        assert!(view.widget().is_destroyed());
        assert!(view.get_draw_sensitive(), "getters stay safe after destroy");
    });
}

#[test]
fn cell_view_maps_offscreen() {
    on_scenario_stack(|| {
        let view = CellView::new_with_text("cell").unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(view.clone()));
        assert!(view.take_widget_error().is_none());
    });
}
