//! Module: hex_toolkit.tests.verify_deep.d06.cells
//! Purpose: Verify cell renderer editing, activation, attribute application and properties.
//! Created: 2026-11-17
//! Architecture: Text and toggle cells run inside a d06 TreeScene so editing and activation
//! take real XTEST keys and clicks; combo and spin editors start from the renderer with an
//! offscreen render context. Signals are recorded as "signal:path[:text]" in one NameLog.

use crate::deep_d06_harness::*;
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::cell_renderer::{
    CellActivation, CellRenderContext, CellRenderer, CellRendererCombo, CellRendererFlags,
    CellRendererPixbuf, CellRendererProgress, CellRendererSpin, CellRendererSpinner,
    CellRendererText, CellRendererToggle, CellValue,
};
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnValue};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

/// A cell rectangle large enough for any editor in these scenarios.
const EDIT_AREA: (u32, u32) = (120, 24);
/// The adjustment of the spin editor: value, lower, upper, step, page and page size.
const SPIN_RANGE: (f64, f64, f64, f64, f64, f64) = (0.0, 0.0, 100.0, 1.0, 10.0, 0.0);

/// An editable text column over the name column whose edited handler writes the store.
fn editable_view(store: &ColumnListStore, log: &NameLog) -> (TreeView, TreeViewColumn) {
    let text_cell = CellRendererText::new();
    text_cell.set_editable(true).unwrap();
    let cell = text_cell.renderer();
    let column =
        TreeViewColumn::new_with_attributes("Name", &cell, &[("text", NAME_COLUMN)]).unwrap();
    let view = TreeView::new_with_model(store).unwrap();
    view.append_column(&column).unwrap();
    let (sink, writer) = (log.clone(), store.clone());
    text_cell.connect_edited(move |event| {
        sink.push(&format!("edited:{}:{}", event.path, event.new_text));
        let row = iter_at(&writer, &event.path);
        writer
            .set_value(&row, NAME_COLUMN, text(&event.new_text))
            .unwrap();
    });
    let sink = log.clone();
    cell.connect_editing_started(move |event| {
        sink.push(&format!("editing-started:{}", event.path));
    });
    let sink = log.clone();
    cell.connect_editing_canceled(move |_| sink.push("editing-canceled"));
    (view, column)
}

/// A render context and activation for starting editors outside a view.
fn offscreen_activation(at: &str) -> (OffscreenHost, Label, CellRenderContext, CellActivation) {
    let host = OffscreenHost::new();
    let label = Label::new("host");
    host.map(&OwnedWidget::new(label.clone()));
    let context = CellRenderContext::for_widget(&label.widget()).unwrap();
    let area = PixelRect::new(0, 0, EDIT_AREA.0, EDIT_AREA.1).unwrap();
    let activation = CellActivation {
        event: None,
        path: at.to_owned(),
        background_area: area,
        cell_area: area,
        flags: CellRendererFlags::FOCUSED,
    };
    (host, label, context, activation)
}

#[test]
fn return_commits_typed_text_through_edited() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let log = NameLog::default();
        let (view, column) = editable_view(&store, &log);
        let tree = TreeScene::open(&view);
        tree.focus_view();
        view.set_cursor(&path("1"), Some(&column), true).unwrap();
        assert!(tree.scene.settle_until(|| view.get_edit_widget().is_some()));
        assert_eq!(take(&log), ["editing-started:1"]);
        let editor = view.get_edit_widget().unwrap();
        assert!(
            tree.scene
                .settle_until(|| editor.entry().widget().has_focus())
        );
        crate::deep_d01_harness::xdotool(&["type", "--delay", "20", "kiwi"]);
        assert!(
            tree.scene
                .settle_until(|| editor.entry().get_text().unwrap() == "kiwi")
        );
        tree.scene.key("Return");
        assert!(tree.scene.settle_until(|| !log.names().is_empty()));
        assert_eq!(take(&log), ["edited:1:kiwi"]);
        assert_eq!(name_of(&store, &iter_at(&store, "1")), "kiwi");
        assert!(view.get_edit_widget().is_none(), "the editor is removed");
        assert!(
            tree.scene.settle_until(|| view.widget().has_focus()),
            "focus returns"
        );
    });
}

#[test]
fn escape_cancels_editing_without_edited() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let log = NameLog::default();
        let (view, column) = editable_view(&store, &log);
        let tree = TreeScene::open(&view);
        tree.focus_view();
        view.set_cursor(&path("2"), Some(&column), true).unwrap();
        assert!(tree.scene.settle_until(|| view.get_edit_widget().is_some()));
        let editor = view.get_edit_widget().unwrap();
        assert!(
            tree.scene
                .settle_until(|| editor.entry().widget().has_focus())
        );
        crate::deep_d01_harness::xdotool(&["type", "--delay", "20", "zz"]);
        assert!(
            tree.scene
                .settle_until(|| editor.entry().get_text().unwrap() == "zz")
        );
        tree.scene.key("Escape");
        assert!(tree.scene.settle_until(|| view.get_edit_widget().is_none()));
        tree.scene.settle_for(INPUT_SETTLE);
        assert_eq!(take(&log), ["editing-started:2", "editing-canceled"]);
        assert!(editor.editing_canceled());
        assert_eq!(name_of(&store, &iter_at(&store, "2")), "elderberry");
    });
}

#[test]
fn a_toggle_click_emits_toggled_only_while_activatable() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let toggle = CellRendererToggle::new();
        let cell = toggle.renderer();
        let column =
            TreeViewColumn::new_with_attributes("Flag", &cell, &[("active", FLAG_COLUMN)]).unwrap();
        let view = TreeView::new_with_model(&store).unwrap();
        view.append_column(&column).unwrap();
        let log = NameLog::default();
        let (sink, writer) = (log.clone(), store.clone());
        toggle.connect_toggled(move |event| {
            sink.push(&format!("toggled:{}", event.path));
            let row = iter_at(&writer, &event.path);
            let flag = matches!(
                writer.get_value(&row, FLAG_COLUMN).unwrap(),
                ColumnValue::Bool(true)
            );
            writer
                .set_value(&row, FLAG_COLUMN, ColumnValue::Bool(!flag))
                .unwrap();
        });
        let tree = TreeScene::open(&view);
        tree.click_row("3", &column, &[]);
        assert!(tree.scene.settle_until(|| !log.names().is_empty()));
        assert_eq!(take(&log), ["toggled:3"]);
        assert!(matches!(
            store.get_value(&iter_at(&store, "3"), FLAG_COLUMN).unwrap(),
            ColumnValue::Bool(true)
        ));
        assert_eq!(selected(&view), ["3"], "the press still selects the row");
        toggle.set_activatable(false).unwrap();
        tree.click_row("4", &column, &[]);
        assert!(tree.scene.settle_until(|| selected(&view) == ["4"]));
        tree.scene.settle_for(INPUT_SETTLE);
        assert!(
            log.names().is_empty(),
            "an inactive toggle ignores the click"
        );
    });
}

#[test]
fn space_on_a_toggle_row_activates_the_cell_instead_of_the_row() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let toggle = CellRendererToggle::new();
        let column = TreeViewColumn::new_with_attributes(
            "Flag",
            &toggle.renderer(),
            &[("active", FLAG_COLUMN)],
        )
        .unwrap();
        let view = TreeView::new_with_model(&store).unwrap();
        view.append_column(&column).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        toggle.connect_toggled(move |event| sink.push(&format!("toggled:{}", event.path)));
        let sink = log.clone();
        view.connect_row_activated(move |event| {
            sink.push(&format!("row-activated:{}", path_text(&event.path)));
        });
        let tree = TreeScene::open(&view);
        view.set_cursor(&path("2"), Some(&column), false).unwrap();
        tree.focus_view();
        tree.scene.key("space");
        assert!(tree.scene.settle_until(|| !log.names().is_empty()));
        tree.scene.settle_for(INPUT_SETTLE);
        assert_eq!(take(&log), ["toggled:2"]);
        tree.scene.key("Return");
        assert!(tree.scene.settle_until(|| !log.names().is_empty()));
        assert_eq!(
            take(&log),
            ["toggled:2"],
            "Return also activates the focus cell"
        );
    });
}

#[test]
fn a_combo_editor_reports_changed_with_the_chosen_row() {
    on_scenario_stack(|| {
        let choices = named_list(&["red", "green", "blue"]);
        let combo = CellRendererCombo::new();
        let renderer = combo.renderer();
        renderer
            .set_property("model", CellValue::Resource(choices_model(&choices)))
            .unwrap();
        renderer
            .set_property("text-column", CellValue::I32(NAME_COLUMN as i32))
            .unwrap();
        renderer
            .set_property("has-entry", CellValue::Bool(false))
            .unwrap();
        renderer
            .set_property("editable", CellValue::Bool(true))
            .unwrap();
        renderer
            .set_property("text", CellValue::String(Some("green".to_owned())))
            .unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        combo.connect_changed(move |event| {
            sink.push(&format!("changed:{}", event.path));
        });
        let sink = log.clone();
        combo.connect_edited(move |event| {
            sink.push(&format!("edited:{}:{}", event.path, event.new_text));
        });
        let (_host, _label, context, activation) = offscreen_activation("4");
        let editor = renderer
            .start_editing(&context, &activation)
            .unwrap()
            .expect("an editable combo cell starts an editor");
        let box_editor = editor.combo_box().expect("a combo editor");
        box_editor.set_active(Some(2)).unwrap();
        assert_eq!(take(&log), ["changed:4"]);
        assert_eq!(editor.entry().get_text().unwrap(), "blue");
        editor.editing_done();
        assert_eq!(take(&log), ["edited:4:blue"]);
        assert!(
            renderer
                .start_editing(&context, &activation)
                .unwrap()
                .is_some(),
            "a finished session lets a new one start"
        );
    });
}

fn choices_model(store: &ColumnListStore) -> hex_toolkit::cell_renderer::CellResource {
    let model: ColumnModel = store.model().clone();
    hex_toolkit::cell_renderer::CellResource::Model(Some(model))
}

#[test]
fn a_spin_editor_commits_its_value_as_text() {
    on_scenario_stack(|| {
        let spin = CellRendererSpin::new();
        let renderer = spin.renderer();
        let (value, lower, upper, step, page, size) = SPIN_RANGE;
        let adjustment = Adjustment::new(value, lower, upper, step, page, size).unwrap();
        renderer
            .set_property(
                "adjustment",
                CellValue::Resource(hex_toolkit::cell_renderer::CellResource::Adjustment(Some(
                    adjustment,
                ))),
            )
            .unwrap();
        renderer
            .set_property("editable", CellValue::Bool(true))
            .unwrap();
        renderer
            .set_property("text", CellValue::String(Some("7".to_owned())))
            .unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        spin.connect_edited(move |event| {
            sink.push(&format!("edited:{}:{}", event.path, event.new_text));
        });
        let (_host, _label, context, activation) = offscreen_activation("0");
        let editor = renderer
            .start_editing(&context, &activation)
            .unwrap()
            .unwrap();
        // The host starts the editor, as a view does: GtkEntry's cell-editable listens for
        // activate only after start_editing (probe gtk3-s04 cells4 editable rows).
        editor.start_editing().unwrap();
        let button = editor.spin_button().expect("a spin editor");
        assert_eq!(button.value(), 7.0, "the editor starts at the cell text");
        button.set_value(42.0).unwrap();
        editor.entry().activate().unwrap();
        assert_eq!(take(&log), ["edited:0:42"]);
        renderer
            .set_property("editable", CellValue::Bool(false))
            .unwrap();
        assert!(
            renderer
                .start_editing(&context, &activation)
                .unwrap()
                .is_none(),
            "a non-editable spin cell starts nothing"
        );
    });
}

#[test]
fn progress_spinner_and_pixbuf_keep_gtk_defaults_and_notify_changes() {
    let progress = CellRendererProgress::new();
    let snapshot = progress.snapshot();
    assert_eq!((snapshot.value, snapshot.pulse), (0, -1));
    assert_eq!((snapshot.text_xalign, snapshot.text_yalign), (0.5, 0.5));
    assert!(snapshot.text.is_none() && !snapshot.inverted);
    let renderer = progress.renderer();
    let log = NameLog::default();
    let sink = log.clone();
    renderer.connect_changed(move |change| {
        sink.push(&change.properties.join(","));
    });
    renderer.set_property("value", CellValue::I32(40)).unwrap();
    renderer
        .set_property("text", CellValue::String(Some("40 %".to_owned())))
        .unwrap();
    assert_eq!(take(&log), ["value", "text"]);
    assert!(matches!(
        renderer.get_property("value").unwrap(),
        CellValue::I32(40)
    ));
    assert!(
        renderer
            .set_property("value", CellValue::Bool(true))
            .is_err()
    );
    assert!(log.names().is_empty(), "a refused value notifies nothing");

    let spinner = CellRendererSpinner::new();
    let snapshot = spinner.snapshot();
    assert!(!snapshot.active);
    assert_eq!(snapshot.pulse, 0);
    let renderer = spinner.renderer();
    let sink = log.clone();
    renderer.connect_changed(move |change| sink.push(&change.properties.join(",")));
    renderer
        .set_property("active", CellValue::Bool(true))
        .unwrap();
    renderer.set_property("pulse", CellValue::U32(3)).unwrap();
    assert_eq!(take(&log), ["active", "pulse"]);
    assert!(spinner.snapshot().active);

    let pixbuf = CellRendererPixbuf::new();
    let renderer = pixbuf.renderer();
    assert_eq!(
        pixbuf.snapshot().stock_size,
        1,
        "stock-size defaults to GTK_ICON_SIZE_MENU"
    );
    assert!(matches!(
        renderer.get_property("icon-name").unwrap(),
        CellValue::String(None)
    ));
    let sink = log.clone();
    renderer.connect_changed(move |change| sink.push(&change.properties.join(",")));
    renderer
        .set_property("icon-name", CellValue::String(Some("folder".to_owned())))
        .unwrap();
    assert!(take(&log).iter().any(|batch| batch.contains("icon-name")));
    assert!(matches!(
        renderer.get_property("icon-name").unwrap(),
        CellValue::String(Some(name)) if name == "folder"
    ));
}

#[test]
fn data_functions_see_applied_attributes_inside_a_notify_freeze() {
    let store = fruit_list();
    let first = CellRendererText::new().renderer();
    let second = CellRendererText::new().renderer();
    let column =
        TreeViewColumn::new_with_attributes("Both", &first, &[("text", NAME_COLUMN)]).unwrap();
    column.pack_start(&second, false).unwrap();
    column.add_attribute(&second, "text", NAME_COLUMN).unwrap();
    let log = NameLog::default();
    for (label, cell) in [("first", &first), ("second", &second)] {
        let sink = log.clone();
        cell.connect_changed(move |change| {
            sink.push(&format!("{label}:notify:{}", change.properties.join(",")));
        });
        let sink = log.clone();
        column
            .set_cell_data_func(
                cell,
                Some(Rc::new(move |_, renderer: &CellRenderer, _, _| {
                    let shown = match renderer.get_property("text").unwrap() {
                        CellValue::String(text) => text.unwrap_or_default(),
                        _ => String::new(),
                    };
                    sink.push(&format!("{label}:func:{shown}"));
                })),
            )
            .unwrap();
    }
    column
        .cell_set_cell_data(&store, &iter_at(&store, "1"), false, false)
        .unwrap();
    assert_eq!(
        take(&log),
        [
            "first:func:apple",
            "first:notify:text",
            "second:func:apple",
            "second:notify:text"
        ],
        "notify is frozen around each cell's attributes and data function"
    );
    column
        .cell_set_cell_data(&store, &iter_at(&store, "1"), false, false)
        .unwrap();
    assert_eq!(
        log.names()
            .iter()
            .filter(|name| name.contains("func"))
            .count(),
        2,
        "the functions run on every row update"
    );
}

#[test]
fn non_editable_cells_never_start_editing() {
    on_scenario_stack(|| {
        let store = fruit_list();
        let (view, column) = name_view(&store);
        let log = NameLog::default();
        let sink = log.clone();
        column.layout().get_cells()[0].connect_editing_started(move |event| {
            sink.push(&format!("editing-started:{}", event.path));
        });
        let tree = TreeScene::open(&view);
        view.set_cursor(&path("1"), Some(&column), true).unwrap();
        tree.scene.settle_for(INPUT_SETTLE);
        assert!(view.get_edit_widget().is_none());
        assert!(log.names().is_empty());
        assert!(!view.has_pending_cell_editing());
    });
}
