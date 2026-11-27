//! Module: hex_toolkit.tests.verify_deep.d06.area
//! Purpose: Verify CellAreaBox packing, attribute application, focus siblings, activation,
//! the add-editable/remove-editable order and context size accumulation.
//! Created: 2026-11-17
//! Architecture: Areas run without a view: rows are applied from d06 fixture stores and an
//! offscreen Label supplies the render context. Signals are recorded into one NameLog.

use crate::deep_d06_harness::*;
use crate::fixture::{NameLog, OffscreenHost};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_area::{CellArea, CellAreaBox, CellContextProperty};
use hex_toolkit::cell_renderer::{
    CellRenderContext, CellRenderer, CellRendererFlags, CellRendererText, CellRendererToggle,
    CellValue,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;

/// The row rectangle areas are activated in.
const ROW_AREA: (u32, u32) = (200, 24);

fn ids(cells: &[CellRenderer]) -> Vec<hex_toolkit::cell_renderer::CellRendererId> {
    cells.iter().map(CellRenderer::id).collect()
}

fn text_of(renderer: &CellRenderer) -> String {
    match renderer.get_property("text").unwrap() {
        CellValue::String(text) => text.unwrap_or_default(),
        other => panic!("text property held {other:?}"),
    }
}

/// An offscreen label whose widget supplies text services to cell contexts.
fn render_host() -> (OffscreenHost, Label, CellRenderContext) {
    let host = OffscreenHost::new();
    let label = Label::new("host");
    host.map(&OwnedWidget::new(label.clone()));
    let context = CellRenderContext::for_widget(&label.widget()).unwrap();
    (host, label, context)
}

fn row_bounds() -> PixelRect {
    PixelRect::new(0, 0, ROW_AREA.0, ROW_AREA.1).unwrap()
}

#[test]
fn cells_keep_their_add_order_through_pack_end_reorder_and_remove() {
    let area_box = CellAreaBox::new().unwrap();
    let area = area_box.area();
    let (a, b, c) = (
        CellRendererText::new().renderer(),
        CellRendererText::new().renderer(),
        CellRendererText::new().renderer(),
    );
    area_box.pack_start(&a, false, false, false).unwrap();
    area_box.pack_end(&b, false, false, false).unwrap();
    area_box.pack_start(&c, true, false, false).unwrap();
    let layout = area.layout();
    assert_eq!(
        ids(&layout.get_cells()),
        ids(&[a.clone(), b.clone(), c.clone()])
    );
    assert!(
        area_box.pack_start(&a, false, false, false).is_err(),
        "a cell packs once"
    );
    layout.reorder(&c, 0).unwrap();
    assert_eq!(
        ids(&layout.get_cells()),
        ids(&[c.clone(), a.clone(), b.clone()])
    );
    let mut visited = Vec::new();
    area.foreach(|cell| {
        visited.push(cell.id());
        false
    });
    assert_eq!(visited, ids(&[c.clone(), a.clone(), b.clone()]));
    area.remove(&a).unwrap();
    assert!(!area.has_renderer(&a));
    assert!(
        area.remove(&a).is_err(),
        "a removed cell cannot be removed twice"
    );
    assert_eq!(ids(&layout.get_cells()), ids(&[c, b]));
}

#[test]
fn apply_attributes_sets_cells_before_ordinary_then_after_handlers() {
    let store = fruit_list();
    let area_box = CellAreaBox::new().unwrap();
    let area = area_box.area();
    let cell = CellRendererText::new().renderer();
    area_box.pack_start(&cell, true, false, false).unwrap();
    area.attribute_connect(&cell, "text", NAME_COLUMN).unwrap();
    assert!(
        area.attribute_connect(&cell, "text", NUMBER_COLUMN)
            .is_err()
    );
    assert_eq!(
        area.attribute_get_column(&cell, "text").unwrap(),
        Some(NAME_COLUMN)
    );
    let log = NameLog::default();
    let (sink, seen) = (log.clone(), cell.clone());
    area.connect_apply_attributes(move |apply| {
        sink.push(&format!(
            "apply:{}:{}:{}:{}",
            apply.path,
            apply.is_expander,
            apply.is_expanded,
            text_of(&seen)
        ));
    });
    let sink = log.clone();
    area.connect_apply_attributes_after(move |apply| sink.push(&format!("after:{}", apply.path)));
    area.apply_attributes(&store, &iter_at(&store, "2"), true, false)
        .unwrap();
    assert_eq!(take(&log), ["apply:2:true:false:elderberry", "after:2"]);
    assert_eq!(area.get_current_path_string().as_deref(), Some("2"));
    let sink = log.clone();
    area.connect_apply_attributes(move |apply| {
        sink.push("stopper");
        apply.stop_emission();
    });
    area.apply_attributes(&store, &iter_at(&store, "0"), false, false)
        .unwrap();
    assert_eq!(
        take(&log),
        ["apply:0:false:false:cherry", "stopper"],
        "stopping the emission skips the after handlers"
    );
    area.attribute_disconnect(&cell, "text").unwrap();
    area.apply_attributes(&store, &iter_at(&store, "1"), false, false)
        .unwrap();
    assert_eq!(
        text_of(&cell),
        "cherry",
        "a disconnected attribute leaves the cell"
    );
}

#[test]
fn focus_siblings_resolve_and_focus_changed_fires_on_every_set() {
    let area_box = CellAreaBox::new().unwrap();
    let area = area_box.area();
    let toggle = CellRendererToggle::new().renderer();
    let label = CellRendererText::new().renderer();
    area_box.pack_start(&toggle, false, false, false).unwrap();
    area_box.pack_start(&label, true, false, false).unwrap();
    area.add_focus_sibling(&toggle, &label).unwrap();
    assert!(area.is_focus_sibling(&toggle, &label));
    assert!(
        area.add_focus_sibling(&toggle, &label).is_err(),
        "no duplicate sibling"
    );
    assert_eq!(
        area.get_focus_from_sibling(&label).map(|cell| cell.id()),
        Some(toggle.id())
    );
    let log = NameLog::default();
    let sink = log.clone();
    area.connect_focus_changed(move |change| {
        sink.push(&format!("focus-changed:{}", change.renderer.is_some()));
    });
    let sink = log.clone();
    area.connect_changed(move |change| {
        sink.push(&format!("notify:{:?}", change.properties));
    });
    area.set_focus_cell(Some(&toggle));
    area.set_focus_cell(Some(&toggle));
    area.set_focus_cell(None);
    assert_eq!(
        take(&log),
        [
            "notify:[FocusCell]",
            "focus-changed:true",
            "focus-changed:true",
            "notify:[FocusCell]",
            "focus-changed:false"
        ],
        "notify::focus-cell only on change, focus-changed on every call"
    );
    area.remove_focus_sibling(&toggle, &label).unwrap();
    assert!(!area.is_focus_sibling(&toggle, &label));
    assert!(area.get_focus_from_sibling(&label).is_none());
}

#[test]
fn activation_toggles_the_first_activatable_cell_of_the_applied_row() {
    let store = fruit_list();
    let (_host, _label, context) = render_host();
    let area_box = CellAreaBox::new().unwrap();
    let area = area_box.area();
    let text = CellRendererText::new().renderer();
    let toggle = CellRendererToggle::new();
    area_box.pack_start(&text, true, false, false).unwrap();
    area_box
        .pack_start(&toggle.renderer(), false, false, false)
        .unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    toggle.connect_toggled(move |event| sink.push(&format!("toggled:{}", event.path)));
    area.apply_attributes(&store, &iter_at(&store, "4"), false, false)
        .unwrap();
    let cell_context = area.create_context();
    assert!(
        area.activate(
            &cell_context,
            &context,
            row_bounds(),
            CellRendererFlags::FOCUSED,
            false
        )
        .unwrap()
    );
    assert_eq!(take(&log), ["toggled:4"]);
    assert!(
        !area
            .activate(
                &cell_context,
                &context,
                row_bounds(),
                CellRendererFlags::FOCUSED,
                true
            )
            .unwrap(),
        "edit-only activation skips activatable cells"
    );
    toggle.renderer().set_sensitive(false).unwrap();
    area.set_focus_cell(Some(&toggle.renderer()));
    assert!(
        !area
            .activate(
                &cell_context,
                &context,
                row_bounds(),
                CellRendererFlags::FOCUSED,
                false
            )
            .unwrap()
    );
    assert!(
        log.names().is_empty(),
        "an insensitive cell is not activated"
    );
}

#[test]
fn editable_activation_adds_then_removes_the_editor_around_edited() {
    let store = fruit_list();
    let (_host, _label, context) = render_host();
    let area_box = CellAreaBox::new().unwrap();
    let area: CellArea = area_box.area();
    let text = CellRendererText::new();
    text.set_editable(true).unwrap();
    let cell = text.renderer();
    area_box.pack_start(&cell, true, false, false).unwrap();
    area.attribute_connect(&cell, "text", NAME_COLUMN).unwrap();
    let log = NameLog::default();
    let holder = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let (sink, parent) = (log.clone(), holder.clone());
    area.connect_add_editable(move |event| {
        sink.push(&format!(
            "add-editable:{}",
            event.path.clone().unwrap_or_default()
        ));
        parent
            .pack_start(event.editor.object(), false, false, 0)
            .unwrap();
    });
    let sink = log.clone();
    area.connect_remove_editable(move |event| {
        sink.push(&format!(
            "remove-editable:{}",
            event.path.clone().unwrap_or_default()
        ));
    });
    let sink = log.clone();
    cell.connect_editing_started(move |event| {
        sink.push(&format!("editing-started:{}", event.path));
    });
    let sink = log.clone();
    text.connect_edited(move |event| {
        sink.push(&format!("edited:{}:{}", event.path, event.new_text));
    });
    area.apply_attributes(&store, &iter_at(&store, "3"), false, false)
        .unwrap();
    let cell_context = area.create_context();
    assert!(
        area.activate(
            &cell_context,
            &context,
            row_bounds(),
            CellRendererFlags::FOCUSED,
            false
        )
        .unwrap()
    );
    assert_eq!(take(&log), ["editing-started:3", "add-editable:3"]);
    let editor = area.get_edit_widget().expect("the area holds the editor");
    assert_eq!(
        area.get_edited_cell().map(|edited| edited.id()),
        Some(cell.id())
    );
    editor.entry().set_text("blueberry").unwrap();
    editor.entry().activate().unwrap();
    assert_eq!(take(&log), ["edited:3:blueberry", "remove-editable:3"]);
    assert!(area.get_edit_widget().is_none() && area.get_edited_cell().is_none());
    area.stop_editing(true).unwrap();
    assert!(log.names().is_empty(), "nothing left to stop");
}

#[test]
fn a_context_keeps_the_widest_row_until_reset() {
    let (_host, _label, context) = render_host();
    let store = named_list(&["a", "a much longer row label", "mid"]);
    let area_box = CellAreaBox::new().unwrap();
    let area = area_box.area();
    let cell = CellRendererText::new().renderer();
    area_box.pack_start(&cell, true, false, false).unwrap();
    area.attribute_connect(&cell, "text", NAME_COLUMN).unwrap();
    let cell_context = area.create_context();
    let log = NameLog::default();
    let sink = log.clone();
    cell_context.connect_changed(move |change| {
        sink.push(&format!("{:?}", change.properties));
    });
    let mut widths = Vec::new();
    for row in ["0", "1", "2"] {
        area.apply_attributes(&store, &iter_at(&store, row), false, false)
            .unwrap();
        area.get_preferred_width(&cell_context, &context).unwrap();
        widths.push(cell_context.get_preferred_width());
    }
    assert!(widths[1].1 > widths[0].1, "a wider row grows the context");
    assert_eq!(widths[2], widths[1], "a narrower row keeps the maximum");
    assert_eq!(
        log.names().first().map(String::as_str),
        // GTK's push freezes notify: natural thaws before minimum (gtk-k06 cell_area.c).
        Some("[NaturalWidth, MinimumWidth]")
    );
    assert_eq!(log.len(), 2, "the narrower row changes nothing");
    cell_context.reset();
    assert_eq!(cell_context.get_preferred_width(), (0, 0));
    assert_eq!(
        log.names().last().map(String::as_str),
        Some(&*format!(
            "{:?}",
            [
                CellContextProperty::NaturalWidth,
                CellContextProperty::MinimumWidth
            ]
        ))
    );
    cell_context.allocate(widths[1].1, ROW_AREA.1 as i32);
    assert_eq!(
        cell_context.get_allocation(),
        (widths[1].1, ROW_AREA.1 as i32)
    );
}
