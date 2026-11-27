//! Module: hex_toolkit.tests.verify_deep.gaps.views
//! Purpose: Verify GTK 3.24 view internals: lazy filter levels, IconView items drawn through its
//! cell area without widgets (presses, double clicks, rubber band, cell activation), TreeView
//! incremental row validation and editor drawing, ListBox row cost and GObject notify.
//! Created: 2026-11-18
//! Architecture: Timing scenes reuse the gap-trees toplevel driver under xvfb-run; input scenes
//! send real XTEST clicks and drags through the d01 Scene; state scenes run offscreen.

use crate::deep_d01_harness::{PRIMARY_BUTTON, Scene, xdotool};
use crate::deep_d02_harness::block_on;
use crate::deep_d06_harness::{
    NAME_COLUMN, iter_at, name_column, named_list, path, path_text, take,
};
use crate::deep_gap_trees::{
    EDITED_ROW, deep_tree, names, offset_editable_view, owned, record_filter, scrolled,
    timed_toplevel, tree_row,
};
use crate::fixture::{NameLog, OffscreenHost, bind_text_services, on_scenario_stack};
use hex_toolkit::ListSelectionMode;
use hex_toolkit::action::{Action, ActionEnvironment, ActionGroup};
use hex_toolkit::cell_area::CellAreaBox;
use hex_toolkit::cell_renderer::{CellRenderer, CellRendererText, CellRendererToggle};
use hex_toolkit::column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnModelFilter, ColumnValue,
};
use hex_toolkit::icon_view::IconView;
use hex_toolkit::list_box::ListBox;
use hex_toolkit::signal::PropertyNotify;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::{OwnedWidget, WidgetChildrenPolicy};
use hex_toolkit::window::OffscreenWindow;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Items of the large IconView scene; with one FlowBoxChild and CellView per item it did not
/// settle within 300 s in a debug build, with item records it takes about 0.6 s.
const MANY_ICON_ITEMS: usize = 1000;
const MANY_ICON_LIMIT: Duration = Duration::from_secs(10);
/// Grid of the input scenes: fixed item width, two columns.
const ITEM_WIDTH: i32 = 60;
const GRID_COLUMNS: i32 = 2;
/// A bin-window point inside the margin, left of and above every item.
const EMPTY_POINT: (i32, i32) = (2, 2);
/// Long enough for late duplicate events after a double click to arrive.
const LATE_EVENTS: Duration = Duration::from_millis(300);
/// Distance between the two double-click presses: within gtk-double-click-time.
const DOUBLE_CLICK_DELAY_MS: &str = "60";
/// Rows of the ListBox timing scene and its bound: 35 ms per row in a debug build. Mapping
/// alone took 3.4 s; the toplevel now also paints every row twice (map, settings refresh), 5.3 s.
const LIST_ROWS: usize = 200;
const LIST_MAP_LIMIT: Duration = Duration::from_millis(7000);
/// Rows of the incremental validation scene and the row changed in it.
const VALIDATION_ROWS: usize = 8;
const CHANGED_ROW: &str = "3";

fn icon_view(names: &[&str]) -> IconView {
    let store = named_list(names);
    let view = IconView::new_with_model(&store).unwrap();
    view.set_text_column(NAME_COLUMN as i32).unwrap();
    view.set_columns(GRID_COLUMNS).unwrap();
    view.set_item_width(ITEM_WIDTH).unwrap();
    view
}

fn record_icons(view: &IconView, log: &NameLog) {
    let sink = log.clone();
    view.connect_selection_changed(move |view| {
        let rows: Vec<String> = view
            .get_selected_items()
            .unwrap()
            .iter()
            .map(path_text)
            .collect();
        sink.push(&format!("selection-changed:{}", rows.join(",")));
    });
    let sink = log.clone();
    view.connect_item_activated(move |event| {
        sink.push(&format!("item-activated:{}", path_text(&event.path)));
    });
}

/// The toplevel point at the centre of an item's padded area or of one of its cells.
fn item_point(scene: &Scene, view: &IconView, at: &str, cell: Option<&CellRenderer>) -> (i32, i32) {
    let rect = view
        .get_cell_rect(&path(at), cell)
        .unwrap()
        .expect("laid out");
    scene.point_in(
        &view.widget(),
        (rect.x() + i64::from(rect.width()) / 2) as i32,
        (rect.y() + i64::from(rect.height()) / 2) as i32,
    )
}

fn activations(log: &NameLog) -> Vec<String> {
    log.names()
        .into_iter()
        .filter(|name| name.starts_with("item-activated"))
        .collect()
}

#[test]
fn a_thousand_item_icon_view_maps_without_a_widget_per_item() {
    on_scenario_stack(|| {
        let names = names(MANY_ICON_ITEMS);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let store = named_list(&names);
        let view = IconView::new_with_model(&store).unwrap();
        view.set_text_column(NAME_COLUMN as i32).unwrap();
        let scene = timed_toplevel(&owned(&scrolled(&owned(&view))), MANY_ICON_LIMIT);
        eprintln!("{MANY_ICON_ITEMS} icon items mapped in {:?}", scene.elapsed);
        assert!(scene.elapsed < MANY_ICON_LIMIT);
        assert!(view.widget().get_mapped());
        let layout = view.allocation().expect("the view is laid out");
        assert_eq!(
            layout.items.len(),
            MANY_ICON_ITEMS,
            "every item is laid out"
        );
        let children = OwnedWidget::new(view.clone())
            .children_with_policy(WidgetChildrenPolicy::All)
            .unwrap();
        assert!(
            children.is_empty(),
            "GTK draws items through the cell area; the view holds {} children",
            children.len()
        );
    });
}

#[test]
fn list_box_rows_map_within_the_per_row_bound() {
    on_scenario_stack(|| {
        let list = ListBox::new();
        for name in names(LIST_ROWS) {
            list.insert(owned(&Label::new(&name)), -1).unwrap();
        }
        let scene = timed_toplevel(&owned(&list), LIST_MAP_LIMIT);
        eprintln!("{LIST_ROWS} list rows mapped in {:?}", scene.elapsed);
        assert!(scene.elapsed < LIST_MAP_LIMIT);
        let last = list.row_at_index(LIST_ROWS as i32 - 1).expect("last row");
        assert!(last.widget().get_mapped(), "every row maps with the list");
    });
}

#[test]
fn icon_view_items_are_drawn_through_the_cell_area() {
    on_scenario_stack(|| {
        let items = ["a", "b", "c", "d"];
        let view = icon_view(&items);
        let host = OffscreenWindow::new().unwrap();
        bind_text_services(&host.widget());
        host.set_child(Some(&OwnedWidget::new(view.clone())))
            .unwrap();
        view.widget().show().unwrap();
        host.render().unwrap();
        let drawn = Rc::new(RefCell::new(Vec::new()));
        let sink = drawn.clone();
        let renderer = view.text_renderer().expect("text cell").renderer();
        let area = view.cell_area().unwrap();
        area.layout()
            .set_cell_data_func(
                &renderer,
                Some(Rc::new(
                    move |_, _, model: &ColumnModel, iter: &ColumnIter| {
                        sink.borrow_mut()
                            .push(path_text(&model.get_path(iter).unwrap()));
                    },
                )),
            )
            .unwrap();
        view.widget().queue_draw().unwrap();
        host.render().unwrap();
        let mut drawn = drawn.borrow().clone();
        drawn.sort();
        drawn.dedup();
        assert_eq!(
            drawn,
            ["0", "1", "2", "3"],
            "every item is drawn by the area"
        );
        host.widget().destroy();
    });
}

#[test]
fn a_real_double_click_activates_the_item_once() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b", "c"]);
        let scene = Scene::open(&OwnedWidget::new(view.clone()));
        let log = NameLog::default();
        record_icons(&view, &log);
        scene.click_at(item_point(&scene, &view, "0", None), PRIMARY_BUTTON);
        assert!(scene.settle_until(|| !log.names().is_empty()));
        scene.settle_for(LATE_EVENTS);
        assert!(activations(&log).is_empty(), "a single click only selects");
        assert_eq!(take(&log), ["selection-changed:0"]);
        scene.move_to(item_point(&scene, &view, "1", None));
        let button = PRIMARY_BUTTON.to_string();
        xdotool(&[
            "click",
            "--repeat",
            "2",
            "--delay",
            DOUBLE_CLICK_DELAY_MS,
            &button,
        ]);
        assert!(scene.settle_until(|| !activations(&log).is_empty()));
        scene.settle_for(LATE_EVENTS);
        assert_eq!(
            take(&log),
            [
                "selection-changed:1",
                "selection-changed:1",
                "item-activated:1"
            ],
            "every plain press reselects (GTK sets dirty); the double press activates once"
        );
    });
}

#[test]
fn single_click_activation_runs_on_the_release() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b"]);
        view.set_activate_on_single_click(true);
        let scene = Scene::open(&OwnedWidget::new(view.clone()));
        let log = NameLog::default();
        record_icons(&view, &log);
        scene.press_at(item_point(&scene, &view, "1", None), PRIMARY_BUTTON);
        assert!(scene.settle_until(|| !log.names().is_empty()));
        assert_eq!(take(&log), ["selection-changed:1"], "the press selects");
        scene.release(PRIMARY_BUTTON);
        assert!(scene.settle_until(|| !log.names().is_empty()));
        scene.settle_for(LATE_EVENTS);
        assert_eq!(take(&log), ["item-activated:1"], "the release activates");
    });
}

#[test]
fn a_rubber_band_drag_selects_the_items_it_crosses() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b", "c", "d"]);
        view.set_selection_mode(ListSelectionMode::Multiple)
            .unwrap();
        let scene = Scene::open(&OwnedWidget::new(view.clone()));
        let log = NameLog::default();
        record_icons(&view, &log);
        let start = scene.point_in(&view.widget(), EMPTY_POINT.0, EMPTY_POINT.1);
        assert_eq!(
            view.get_path_at_pos(i64::from(EMPTY_POINT.0), i64::from(EMPTY_POINT.1))
                .unwrap(),
            None,
            "the band starts on empty space"
        );
        scene.press_at(start, PRIMARY_BUTTON);
        let end = item_point(&scene, &view, "1", None);
        scene.move_to(((start.0 + end.0) / 2, (start.1 + end.1) / 2));
        scene.move_to(end);
        assert!(scene.settle_until(|| {
            log.names()
                .last()
                .is_some_and(|last| last == "selection-changed:0,1")
        }));
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(LATE_EVENTS);
        assert_eq!(
            view.get_selected_items()
                .unwrap()
                .iter()
                .map(path_text)
                .collect::<Vec<_>>(),
            ["0", "1"],
            "the first row's items meet the band, the second row's do not"
        );
        let settled = log.names().len();
        scene.move_to(item_point(&scene, &view, "3", None));
        scene.settle_for(LATE_EVENTS);
        assert_eq!(log.names().len(), settled, "the release ended the band");
    });
}

#[test]
fn a_press_on_an_activatable_cell_activates_it() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b"]);
        let toggle = CellRendererToggle::new();
        toggle.set_activatable(true).unwrap();
        let area = view.cell_area().unwrap();
        area.layout_pack_start(&toggle.renderer(), false).unwrap();
        let toggled = NameLog::default();
        let sink = toggled.clone();
        toggle.connect_toggled(move |event| sink.push(&format!("toggled:{}", event.path)));
        let scene = Scene::open(&OwnedWidget::new(view.clone()));
        let log = NameLog::default();
        record_icons(&view, &log);
        let renderer = view.text_renderer().expect("text cell").renderer();
        scene.click_at(
            item_point(&scene, &view, "0", Some(&renderer)),
            PRIMARY_BUTTON,
        );
        assert!(scene.settle_until(|| !log.names().is_empty()));
        scene.settle_for(LATE_EVENTS);
        assert!(
            toggled.names().is_empty(),
            "the text cell is not activatable"
        );
        scene.click_at(
            item_point(&scene, &view, "1", Some(&toggle.renderer())),
            PRIMARY_BUTTON,
        );
        assert!(scene.settle_until(|| !toggled.names().is_empty()));
        assert_eq!(toggled.names(), ["toggled:1"]);
        let (cursor, cell) = view.get_cursor().unwrap();
        assert_eq!(cursor.as_ref().map(path_text).as_deref(), Some("1"));
        assert!(
            cell.is_some_and(|cell| cell.id() == toggle.renderer().id()),
            "the activatable cell under the press becomes the cursor cell"
        );
    });
}

/// A one-column view mapped offscreen whose name cell records every row it is given.
fn recorded_view(rows: usize) -> (OffscreenHost, TreeView, ColumnListStore, NameLog) {
    let names = names(rows);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let store = named_list(&names);
    let model = store.model().clone();
    let view = TreeView::new_with_model(&model).unwrap();
    view.set_headers_visible(false).unwrap();
    let (column, cell) = name_column("Name");
    view.append_column(&column).unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    column
        .set_cell_data_func(
            &cell,
            Some(Rc::new(
                move |_, _, model: &ColumnModel, iter: &ColumnIter| {
                    sink.push(&path_text(&model.get_path(iter).unwrap()));
                },
            )),
        )
        .unwrap();
    let host = OffscreenHost::new();
    host.map(&owned(&view));
    (host, view, store, log)
}

/// Measures the view again after a queued resize; returns its natural height.
fn remeasured_height(view: &TreeView) -> i32 {
    view.widget().queue_resize().unwrap();
    view.widget().get_preferred_size().unwrap().1.height
}

#[test]
fn tree_rows_are_validated_once_and_again_only_when_they_change() {
    on_scenario_stack(|| {
        let (_host, view, store, log) = recorded_view(VALIDATION_ROWS);
        let model = store.model().clone();
        let height = remeasured_height(&view);
        take(&log);
        assert_eq!(remeasured_height(&view), height);
        assert!(
            log.names().is_empty(),
            "validated rows keep their sizes: {:?}",
            log.names()
        );
        let iter = iter_at(&model, CHANGED_ROW);
        model
            .set_value(
                &iter,
                NAME_COLUMN,
                ColumnValue::String(Some("changed".into())),
            )
            .unwrap();
        take(&log);
        assert_eq!(remeasured_height(&view), height);
        let measured = take(&log);
        assert!(
            !measured.is_empty() && measured.iter().all(|row| row == CHANGED_ROW),
            "only the changed row is validated again: {measured:?}"
        );
        let row_height = height / VALIDATION_ROWS as i32;
        store.insert_with_values(-1, &tree_row("new")).unwrap();
        take(&log);
        assert_eq!(remeasured_height(&view), height + row_height);
        let measured = take(&log);
        let inserted = VALIDATION_ROWS.to_string();
        assert!(
            !measured.is_empty() && measured.iter().all(|row| *row == inserted),
            "an inserted row is the only new one: {measured:?}"
        );
    });
}

#[test]
fn the_tree_view_draw_paints_its_editor_child() {
    on_scenario_stack(|| {
        let (content, view, column) = offset_editable_view();
        let scene = Scene::open(&owned(&content));
        let row = path(EDITED_ROW);
        view.set_cursor(&row, Some(&column), true).unwrap();
        assert!(scene.settle_until(|| view.get_edit_widget().is_some()));
        let editor = view.get_edit_widget().unwrap().widget();
        let draws = NameLog::default();
        let sink = draws.clone();
        editor
            .connect_draw(move |_| {
                sink.push("editor-draw");
                false
            })
            .unwrap();
        let bin = view.get_bin_window().expect("realized bin window");
        block_on(bin.invalidate_rect(None, false)).unwrap();
        block_on(bin.process_updates(false)).unwrap();
        assert!(
            scene.settle_until(|| !draws.names().is_empty()),
            "an expose of the bin window paints its child, as gtk_container_propagate_draw"
        );
        view.stop_cell_editing(true);
        take(&draws);
        block_on(bin.invalidate_rect(None, false)).unwrap();
        block_on(bin.process_updates(false)).unwrap();
        scene.settle_for(LATE_EVENTS);
        assert!(draws.names().is_empty(), "a removed editor is not drawn");
    });
}

#[test]
fn a_filter_forwards_child_toggles_only_for_rows_in_built_levels() {
    let store = deep_tree();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let log = NameLog::default();
    record_filter(&filter, &log);
    let a00 = iter_at(&store, "0:0:0");
    store
        .insert_with_values(Some(&a00), -1, &tree_row("a000"))
        .unwrap();
    assert!(
        log.names().is_empty(),
        "a00's parent level was never built: {:?}",
        log.names()
    );
    let leaf = store.insert_with_values(None, -1, &tree_row("b")).unwrap();
    assert_eq!(take(&log), ["inserted:1"], "the root level is built");
    store
        .insert_with_values(Some(&leaf), -1, &tree_row("b0"))
        .unwrap();
    assert_eq!(
        take(&log),
        ["toggled:1"],
        "b's own level is unbuilt: only has-child-toggled reaches the filter"
    );
    let mut parent = ColumnIter::invalid();
    let mut child = ColumnIter::invalid();
    assert!(filter.get_iter(&mut parent, &path("1")).unwrap());
    assert!(filter.iter_children(&mut child, Some(&parent)).unwrap());
    store
        .insert_with_values(Some(&leaf), -1, &tree_row("b1"))
        .unwrap();
    assert_eq!(take(&log), ["inserted:1:1"], "the built level reports rows");
}

#[test]
fn converting_a_child_path_builds_the_levels_on_the_way() {
    let store = deep_tree();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let log = NameLog::default();
    record_filter(&filter, &log);
    assert_eq!(
        filter
            .convert_child_path_to_path(&path("0:0:0"))
            .unwrap()
            .as_ref()
            .map(path_text)
            .as_deref(),
        Some("0:0:0")
    );
    assert!(log.names().is_empty(), "building a level is silent");
    let a0 = iter_at(&store, "0:0");
    store
        .insert_with_values(Some(&a0), -1, &tree_row("a01"))
        .unwrap();
    assert_eq!(
        take(&log),
        ["inserted:0:0:1"],
        "the converted path's level is built"
    );
}

#[test]
fn refiltering_a_shown_parent_announces_it_and_toggles_without_its_children() {
    let store = deep_tree();
    let filter = ColumnModelFilter::new(&store, None).unwrap();
    let shown = Rc::new(std::cell::Cell::new(false));
    let visible = shown.clone();
    filter
        .set_visible_func(move |model, iter| {
            visible.get() || model.iter_parent(&mut ColumnIter::invalid(), iter).unwrap()
        })
        .unwrap();
    let log = NameLog::default();
    record_filter(&filter, &log);
    shown.set(true);
    filter.refilter().unwrap();
    assert_eq!(
        take(&log),
        ["inserted:0", "toggled:0"],
        "gtk_tree_model_filter_update_children: no row-inserted below an unbuilt level"
    );
}

/// Records every GObject notify of a non-widget object as "notify:name".
fn record_notify(log: &NameLog) -> impl Fn(&PropertyNotify) + 'static {
    let sink = log.clone();
    move |event| sink.push(&format!("notify:{}", event.name))
}

#[test]
fn icon_view_properties_notify_through_the_widget_before_the_typed_signal() {
    on_scenario_stack(|| {
        let view = icon_view(&["a", "b"]);
        let log = NameLog::default();
        let sink = log.clone();
        view.widget().connect_notify(None, move |event| {
            sink.push(&format!("notify:{}", event.name));
        });
        let sink = log.clone();
        view.connect_property_changed(move |change| {
            sink.push(&format!("typed:{}", change.property.name()));
        });
        let margins = NameLog::default();
        let sink = margins.clone();
        view.widget().connect_notify(Some("columns"), move |event| {
            sink.push(event.name);
        });
        view.set_columns(GRID_COLUMNS + 1).unwrap();
        view.set_columns(GRID_COLUMNS + 1).unwrap();
        view.set_selection_mode(ListSelectionMode::Multiple)
            .unwrap();
        view.set_reorderable(true).unwrap();
        view.set_model(None).unwrap();
        assert_eq!(
            take(&log),
            [
                "notify:columns",
                "typed:columns",
                "notify:selection-mode",
                "typed:selection-mode",
                // gtk_drag_source_set adds the button events first (V/probes/gtk-k05/
                // drag_events.out and icon_view.out).
                "notify:events",
                "notify:reorderable",
                "typed:reorderable",
                "notify:model",
                "typed:model"
            ],
            "one notify per change, none for an equal value"
        );
        assert_eq!(
            margins.names(),
            ["columns"],
            "notify::columns hears only columns"
        );
    });
}

#[test]
fn cell_renderers_notify_each_changed_property() {
    let renderer = CellRendererText::new().renderer();
    let log = NameLog::default();
    renderer.connect_notify(None, record_notify(&log));
    let detail = NameLog::default();
    renderer.connect_notify(Some("yalign"), record_notify(&detail));
    let sink = log.clone();
    renderer.connect_changed(move |change| {
        sink.push(&format!("typed:{}", change.properties.join(",")));
    });
    renderer.set_alignment(0.25, 0.75).unwrap();
    renderer.set_alignment(0.25, 0.75).unwrap();
    renderer.set_alignment(0.25, 0.5).unwrap();
    assert_eq!(
        take(&log),
        // GTK's setter freezes notify: yalign thaws first (gtk-k06 renderer_methods.c).
        [
            "notify:yalign",
            "notify:xalign",
            "typed:yalign,xalign",
            "notify:yalign",
            "typed:yalign"
        ],
        "gtk_cell_renderer_set_alignment notifies only the coordinates that changed"
    );
    assert_eq!(detail.names(), ["notify:yalign", "notify:yalign"]);
}

#[test]
fn cell_areas_notify_their_own_properties() {
    let area = CellAreaBox::new().unwrap().area();
    let first = CellRendererText::new().renderer();
    let second = CellRendererText::new().renderer();
    area.layout_pack_start(&first, false).unwrap();
    area.layout_pack_start(&second, false).unwrap();
    let log = NameLog::default();
    area.connect_notify(None, record_notify(&log));
    let focus = NameLog::default();
    area.connect_notify(Some("focus-cell"), record_notify(&focus));
    area.set_spacing(4);
    area.set_spacing(4);
    area.set_focus_cell(Some(&second));
    area.set_focus_cell(Some(&second));
    assert_eq!(take(&log), ["notify:spacing", "notify:focus-cell"]);
    assert_eq!(focus.names(), ["notify:focus-cell"]);
}

#[test]
fn actions_and_groups_notify_like_gobject() {
    let environment = ActionEnvironment::default();
    let action = Action::new(&environment, "open", Some("Open"), None, None).unwrap();
    let group = ActionGroup::new(&environment, "files");
    group.add_action(&action).unwrap();
    let log = NameLog::default();
    action.connect_notify(None, record_notify(&log));
    let sink = log.clone();
    action.connect_changed(move |change| {
        sink.push(&format!("typed:{}", change.property.name()));
    });
    let groups = NameLog::default();
    group.connect_notify(None, record_notify(&groups));
    action.set_label(Some("Open file")).unwrap();
    action.set_label(Some("Open file")).unwrap();
    group.set_sensitive(false);
    group.set_sensitive(false);
    let relabel = [
        "notify:label",
        "typed:label",
        "notify:short-label",
        "typed:short-label",
    ];
    let mut expected = [relabel, relabel].concat();
    expected.extend(["notify:sensitive", "typed:sensitive"]);
    assert_eq!(
        take(&log),
        expected,
        "gtk_action_set_label notifies label without an equality check and, while no short \
         label is set, short-label; the group's sensitivity notifies its members"
    );
    assert_eq!(take(&groups), ["notify:sensitive"]);
}
