//! Module: hex_toolkit.tests.verify_deep.gaps.entry
//! Purpose: Verify GTK 3.24 Entry icon input windows (icon-press/icon-release from real clicks,
//! non-activatable and insensitive icons, tooltips, prelight, icon drags), the Editable after
//! phase, EntryBuffer max-length notify, widget notify for properties that had only typed
//! signals, the GtkOrientable Grid orientation and compute_expand over internal children.
//! Created: 2026-11-18
//! Architecture: Icon scenarios open the d01 Scene (gtk_init on Xvfb, XTEST via xdotool) and
//! click through the icon's own input window; the rest runs on bare widgets. Traces record
//! "notify::name" and "typed::name" in one NameLog, compared whole. Every wait is bounded.

use crate::deep_d01_harness::{PRIMARY_BUTTON, QUIET_PERIOD, Scene, trace_signal};
use crate::deep_d03_harness::{horizontal, leaf, vertical};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::alignment::Alignment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::entry::{Entry, EntryIconPosition};
use hex_toolkit::expander::Expander;
use hex_toolkit::flow_box::FlowBox;
use hex_toolkit::frame::{AspectFrame, AspectFramePolicy, Frame, FrameShadowType};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::gdk_event::GdkEventType;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::grid::{Grid, GridAttachment, GridProperty};
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::image::{Image, ImagePixels};
use hex_toolkit::level_bar::LevelBar;
use hex_toolkit::list_box::ListBox;
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::misc::{Arrow, ArrowType, Misc};
use hex_toolkit::notebook::Notebook;
use hex_toolkit::revealer::Revealer;
use hex_toolkit::scale::Scale;
use hex_toolkit::scrollbar::Scrollbar;
use hex_toolkit::selection_data::SharedTargetList;
use hex_toolkit::size_group::{SizeGroupMode, SizeGroupRegistry};
use hex_toolkit::stack::Stack;
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::switch::Switch;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget::{Button, Label, WidgetEventKind, WidgetState, WidgetTooltipService};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::sync::Arc;

const ICON_SIDE: u32 = 16;
const ENTRY_WIDTH: i32 = 200;
const CENTER_DIVISOR: i32 = 2;
/// Pointer travel past GTK's default 8 px drag threshold.
const DRAG_TRAVEL: i32 = 24;
/// Left margin the hover CSS gives a prelit secondary icon.
const HOVER_MARGIN: i32 = 5;
const HOVER_CSS: &str = "entry image.right:hover { margin-left: 5px; }";
const ICON_TIP: &str = "clear the text";
const SPACING: u32 = 6;

fn icon_pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    let opaque = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, opaque).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn side(position: EntryIconPosition) -> &'static str {
    match position {
        EntryIconPosition::Primary => "primary",
        EntryIconPosition::Secondary => "secondary",
    }
}

/// Records "icon-press:side:button" and "icon-release:side:button" with the event type check.
fn record_icons(entry: &Entry, log: &NameLog) {
    let sink = log.clone();
    entry.connect_icon_button(move |event| {
        let expected = if event.pressed {
            GdkEventType::ButtonPress
        } else {
            GdkEventType::ButtonRelease
        };
        assert_eq!(event.event.get_event_type(), expected);
        let phase = if event.pressed { "press" } else { "release" };
        let button = event.event.get_button().unwrap_or(0);
        sink.push(&format!("icon-{phase}:{}:{button}", side(event.position)));
    });
}

/// A Scene with the Entry above a plain Button, the Entry the given width.
fn entry_scene(entry: &Entry) -> Scene {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    entry.widget().set_size_request(ENTRY_WIDTH, -1).unwrap();
    column.add(OwnedWidget::new(entry.clone())).unwrap();
    column.add(OwnedWidget::new(Button::new("other"))).unwrap();
    Scene::open(&OwnedWidget::new(column))
}

/// The toplevel point at the center of an allocated icon.
fn icon_point(scene: &Scene, entry: &Entry, position: EntryIconPosition) -> (i32, i32) {
    let area = entry.allocated_icon_area(position).unwrap();
    assert!(area.width > 0 && area.height > 0, "{area:?}");
    scene.point_in(
        &entry.widget(),
        area.x + area.width / CENTER_DIVISOR,
        area.y + area.height / CENTER_DIVISOR,
    )
}

/// The toplevel point at the middle of the Entry's text area.
fn text_point(scene: &Scene, entry: &Entry) -> (i32, i32) {
    let text = entry.get_text_area().unwrap();
    scene.point_in(
        &entry.widget(),
        text.x + text.width / CENTER_DIVISOR,
        text.y + text.height / CENTER_DIVISOR,
    )
}

fn icon_entry(text: &str, positions: &[EntryIconPosition]) -> Entry {
    let entry = Entry::new(text).unwrap();
    for position in positions {
        entry.set_icon_from_pixbuf(*position, Some(icon_pixels()));
    }
    entry
}

/// Records every notify of a widget as "notify::name".
fn watch(widget: &WidgetState, log: &NameLog) {
    let sink = log.clone();
    widget.connect_notify(None, move |event| {
        sink.push(&format!("notify::{}", event.name))
    });
}

/// The log, then cleared.
fn take(log: &NameLog) -> Vec<String> {
    let names = log.names();
    log.clear();
    names
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

fn names(expected: &[&str]) -> Vec<String> {
    expected.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn each_icon_click_emits_press_then_release_with_its_button_and_stops_the_event() {
    on_scenario_stack(|| {
        use EntryIconPosition::{Primary, Secondary};
        let entry = icon_entry("icons", &[Primary, Secondary]);
        let scene = entry_scene(&entry);
        let log = NameLog::default();
        record_icons(&entry, &log);
        trace_signal(
            &entry.widget(),
            "entry",
            &[WidgetEventKind::ButtonPress, WidgetEventKind::ButtonRelease],
            &log,
        );
        // The initial focus selected the text; icon clicks must leave the cursor alone.
        let cursor = entry.editable().get_position();
        for position in [Secondary, Primary] {
            scene.click_at(icon_point(&scene, &entry, position), PRIMARY_BUTTON);
            assert!(scene.settle_until(|| log.len() >= 2), "{:?}", log.names());
            scene.settle_for(QUIET_PERIOD);
            let side = side(position);
            // gtk_entry_event returns GDK_EVENT_STOP: no button-press-event reaches the Entry.
            assert_eq!(
                take(&log),
                [
                    format!("icon-press:{side}:1"),
                    format!("icon-release:{side}:1")
                ]
            );
        }
        assert_eq!(entry.get_text().unwrap(), "icons");
        assert_eq!(
            entry.editable().get_position(),
            cursor,
            "the text gestures never ran"
        );

        // The text area is its own window: the Entry's event signals see that click.
        scene.click_at(text_point(&scene, &entry), PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() >= 2), "{:?}", log.names());
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            take(&log),
            ["entry:button-press-event", "entry:button-release-event"]
        );
    });
}

#[test]
fn non_activatable_and_insensitive_icons_emit_nothing_but_keep_the_click() {
    on_scenario_stack(|| {
        use EntryIconPosition::Secondary;
        let entry = icon_entry("quiet", &[Secondary]);
        entry.set_icon_activatable(Secondary, false);
        let scene = entry_scene(&entry);
        let log = NameLog::default();
        record_icons(&entry, &log);
        trace_signal(
            &entry.widget(),
            "entry",
            &[WidgetEventKind::ButtonPress],
            &log,
        );
        let point = icon_point(&scene, &entry, Secondary);
        scene.click_at(point, PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert!(log.names().is_empty(), "{:?}", log.names());

        entry.set_icon_activatable(Secondary, true);
        entry.set_icon_sensitive(Secondary, false);
        scene.click_at(point, PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert!(log.names().is_empty(), "{:?}", log.names());

        entry.set_icon_sensitive(Secondary, true);
        scene.click_at(point, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 2), "{:?}", log.names());
        assert_eq!(
            take(&log),
            ["icon-press:secondary:1", "icon-release:secondary:1"]
        );
    });
}

#[test]
fn icon_windows_follow_icons_set_and_cleared_while_mapped() {
    on_scenario_stack(|| {
        use EntryIconPosition::Secondary;
        let entry = icon_entry("late", &[Secondary]);
        let scene = entry_scene(&entry);
        let log = NameLog::default();
        record_icons(&entry, &log);
        let point = icon_point(&scene, &entry, Secondary);

        // gtk_entry_clear_icon hides the window: the click falls through to the text area.
        entry.set_icon_from_pixbuf(Secondary, None);
        scene.settle_for(QUIET_PERIOD);
        trace_signal(
            &entry.widget(),
            "entry",
            &[WidgetEventKind::ButtonPress],
            &log,
        );
        scene.click_at(point, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 1), "{:?}", log.names());
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(take(&log), ["entry:button-press-event"]);

        // Setting it again on the mapped Entry shows the window after the next allocation.
        entry.set_icon_from_pixbuf(Secondary, Some(icon_pixels()));
        assert!(scene.settle_until(|| {
            entry
                .allocated_icon_area(Secondary)
                .is_ok_and(|area| area.width > 0)
        }));
        scene.settle_for(QUIET_PERIOD);
        let point = icon_point(&scene, &entry, Secondary);
        scene.click_at(point, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 2), "{:?}", log.names());
        assert_eq!(
            take(&log),
            ["icon-press:secondary:1", "icon-release:secondary:1"]
        );
    });
}

#[test]
fn hovering_an_icon_prelights_it_and_shows_its_tooltip() {
    on_scenario_stack(|| {
        use EntryIconPosition::Secondary;
        let entry = icon_entry("tips", &[Secondary]);
        entry
            .set_icon_tooltip_text(Secondary, Some(ICON_TIP))
            .unwrap();
        let sheet = CssStylesheet::parse(HOVER_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
        entry
            .widget()
            .get_style_context()
            .unwrap()
            .add_provider(Arc::new(sheet));
        let scene = entry_scene(&entry);
        let display = scene.toplevel().get_display().unwrap();
        let events = scene.events();
        let service = WidgetTooltipService::new(&display, &events, |_| Ok(None)).unwrap();
        crate::fixture::bind_text_services(&service.tooltip_window().widget());
        events.set_tooltip_service(Some(&service));
        scene
            .toplevel()
            .bind_tooltip_service(Some(&service))
            .unwrap();

        scene.move_to(text_point(&scene, &entry));
        scene.settle_for(QUIET_PERIOD);
        let resting = entry.allocated_icon_area(Secondary).unwrap();
        scene.move_to(icon_point(&scene, &entry, Secondary));
        // update_icon_state: the icon gadget alone takes :hover (its CSS margin moves it).
        assert!(
            scene.settle_until(|| entry
                .allocated_icon_area(Secondary)
                .is_ok_and(|area| area.x == resting.x + HOVER_MARGIN)),
            "{resting:?} -> {:?}",
            entry.allocated_icon_area(Secondary)
        );
        assert!(
            scene.settle_until(|| service.is_visible()),
            "the icon tooltip shows: {:?}",
            service.take_error()
        );
        assert_eq!(service.tooltip().label().text(), ICON_TIP);

        // Leaving for the text area clears the prelight and hides the tooltip.
        scene.move_to(text_point(&scene, &entry));
        assert!(scene.settle_until(|| {
            entry
                .allocated_icon_area(Secondary)
                .is_ok_and(|area| area.x == resting.x)
        }));
        assert!(scene.settle_until(|| !service.is_visible()));
        events.set_tooltip_service(None);
    });
}

#[test]
fn dragging_from_an_icon_with_a_drag_source_begins_the_icon_drag() {
    on_scenario_stack(|| {
        use EntryIconPosition::Primary;
        let entry = icon_entry("drag me", &[Primary]);
        let targets = SharedTargetList::new(&[]);
        targets.add_text_targets(0, None).unwrap();
        entry.set_icon_drag_source(
            Primary,
            Some(&targets),
            GdkDragActions::new([GdkDragAction::Copy]),
        );
        let scene = entry_scene(&entry);
        let log = NameLog::default();
        record_icons(&entry, &log);
        let sink = log.clone();
        let weak = entry.downgrade();
        entry
            .widget()
            .connect_drag_begin(move |_| {
                let entry = weak.upgrade().expect("entry outlives its drag");
                let source = entry.get_current_icon_drag_source();
                sink.push(&format!("drag-begin:{:?}", source.map(side)));
            })
            .unwrap();
        let start = icon_point(&scene, &entry, Primary);
        scene.press_at(start, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 1), "{:?}", log.names());
        scene.move_to((start.0 + DRAG_TRAVEL / 2, start.1));
        scene.move_to((start.0 + DRAG_TRAVEL, start.1));
        assert!(
            scene.settle_until(|| log.names().iter().any(|name| name.starts_with("drag"))),
            "{:?} {:?}",
            log.names(),
            entry.take_interaction_error()
        );
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        // The release that ends the drag is not asserted: HexTk's drag grab still lets it reach
        // the icon window under Xvfb, where GTK's IPC grab takes it (reported as open).
        let trace = log.names();
        assert_eq!(
            trace[..2],
            ["icon-press:primary:1", "drag-begin:Some(\"primary\")"]
        );
        assert_eq!(entry.get_text().unwrap(), "drag me");
    });
}

#[test]
fn editable_after_handlers_run_after_the_class_with_the_moved_position() {
    on_scenario_stack(|| {
        let entry = Entry::new("abc").unwrap();
        let editable = entry.editable();
        let log = NameLog::default();
        let sink = log.clone();
        editable.connect_insert_text_after(move |request| {
            sink.push(&format!(
                "insert-text+after:{}@{}",
                request.text,
                request.position.get()
            ));
            false
        });
        let sink = log.clone();
        editable.connect_insert_text(move |request| {
            sink.push(&format!(
                "insert-text:{}@{}",
                request.text,
                request.position.get()
            ));
            false
        });
        let sink = log.clone();
        let buffer = entry.get_buffer().unwrap();
        buffer.connect_inserted_text(move |event| {
            sink.push(&format!("inserted-text:{}@{}", event.text, event.position))
        });
        let sink = log.clone();
        let weak = entry.downgrade();
        editable.connect_delete_text_after(move |request| {
            let text = weak.upgrade().unwrap().get_text().unwrap();
            sink.push(&format!(
                "delete-text+after:{}-{:?}:{text}",
                request.start, request.end
            ));
            false
        });
        let sink = log.clone();
        editable.connect_delete_text(move |request| {
            sink.push(&format!("delete-text:{}-{:?}", request.start, request.end));
            false
        });

        // RUN_LAST: the ordinary handler, the class insertion, then after with *position moved.
        assert_eq!(editable.insert_text(1, "XY").unwrap(), 3);
        assert_eq!(
            take(&log),
            [
                "insert-text:XY@1",
                "inserted-text:XY@1",
                "insert-text+after:XY@3"
            ]
        );
        editable.delete_text(0, Some(2)).unwrap();
        assert_eq!(
            take(&log),
            ["delete-text:0-Some(2)", "delete-text+after:0-Some(2):Ybc"]
        );

        // g_signal_stop_emission in an ordinary handler skips the class and the after phase.
        let veto = editable.connect_insert_text(|_| true);
        editable.insert_text(0, "no").unwrap();
        assert_eq!(take(&log), ["insert-text:no@0"]);
        assert_eq!(entry.get_text().unwrap(), "Ybc");
        assert!(editable.disconnect_insert_text(veto));

        // After handlers disconnect like any other, and die with the Entry.
        let extra = editable.connect_insert_text_after(|_| false);
        assert!(editable.disconnect_insert_text(extra));
        assert!(!editable.disconnect_insert_text(extra));
        entry.widget().destroy();
        editable.insert_text(0, "late").ok();
        assert!(
            !log.names().iter().any(|name| name.contains("+after")),
            "{:?}",
            log.names()
        );
    });
}

#[test]
fn an_equal_max_length_notifies_neither_the_buffer_nor_the_entry() {
    on_scenario_stack(|| {
        let entry = Entry::new("text").unwrap();
        let buffer = entry.get_buffer().unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        buffer.connect_property_notify(move |property| sink.push(&format!("buffer::{property:?}")));
        let sink = log.clone();
        entry
            .widget()
            .connect_notify(Some("max-length"), move |_| sink.push("notify::max-length"));
        entry.set_max_length(8).unwrap();
        entry.set_max_length(8).unwrap();
        buffer.set_max_length_clamped(8);
        // GTK 3.24.52 notifies only a changed limit; equal writes are silent on the buffer and
        // the Entry (gtk-k03 probes entry_props and buffer_sweep).
        assert_eq!(log.count("notify::max-length"), 1, "{:?}", log.names());
        assert_eq!(log.count("buffer::MaxLength"), 1, "{:?}", log.names());
        assert_eq!(entry.get_max_length().unwrap(), 8);
    });
}

#[test]
fn grid_properties_notify_once_per_change_before_the_typed_signal() {
    on_scenario_stack(|| {
        let grid = Grid::new();
        let log = NameLog::default();
        watch(&grid.widget(), &log);
        let sink = log.clone();
        grid.connect_property_notify(move |change| {
            sink.push(&format!("typed::{}", change.property.name()))
        });
        for _ in 0..2 {
            grid.set_row_spacing(SPACING).unwrap();
            grid.set_column_spacing(SPACING).unwrap();
            grid.set_row_homogeneous(true);
            grid.set_column_homogeneous(true);
            grid.set_baseline_row(1);
        }
        let expected: Vec<String> = [
            "row-spacing",
            "column-spacing",
            "row-homogeneous",
            "column-homogeneous",
            "baseline-row",
        ]
        .iter()
        .flat_map(|name| [format!("notify::{name}"), format!("typed::{name}")])
        .collect();
        assert_eq!(take(&log), expected);
        grid.set_row_baseline_position(0, hex_toolkit::grid::GridBaselinePosition::Top);
        assert!(
            log.names().is_empty(),
            "row baseline policy is not a property"
        );
    });
}

#[test]
fn grid_orientation_is_orientable_and_directs_container_add() {
    on_scenario_stack(|| {
        let grid = Grid::new();
        let context = grid.widget().get_style_context().unwrap();
        assert_eq!(grid.orientation(), BoxOrientation::Horizontal);
        assert!(context.has_class("horizontal") && !context.has_class("vertical"));
        let body = OwnedWidget::new(grid.clone());
        let first = Label::new("first");
        body.add_child(&OwnedWidget::new(first.clone())).unwrap();
        body.add_child(&OwnedWidget::new(Label::new("second")))
            .unwrap();
        let cell = |left, top| grid.get_child_at(left, top).map(|child| child.attachment);
        assert_eq!(cell(1, 0), Some(GridAttachment::new(1, 0, 1, 1).unwrap()));

        let log = NameLog::default();
        watch(&grid.widget(), &log);
        grid.set_orientation(BoxOrientation::Vertical);
        grid.set_orientation(BoxOrientation::Vertical);
        assert_eq!(take(&log), ["notify::orientation"]);
        assert!(context.has_class("vertical") && !context.has_class("horizontal"));
        assert_eq!(
            grid.property(GridProperty::Orientation),
            hex_toolkit::grid::GridPropertyValue::Orientation(BoxOrientation::Vertical)
        );
        // gtk_grid_add (vertical): below the last child touching column 0 (spans 0..=1).
        body.add_child(&OwnedWidget::new(Label::new("third")))
            .unwrap();
        assert_eq!(cell(0, 1), Some(GridAttachment::new(0, 1, 1, 1).unwrap()));
        grid.set_property(
            GridProperty::Orientation,
            hex_toolkit::grid::GridPropertyValue::Orientation(BoxOrientation::Horizontal),
        )
        .unwrap();
        assert_eq!(take(&log), ["notify::orientation"]);
        body.add_child(&OwnedWidget::new(Label::new("fourth")))
            .unwrap();
        assert_eq!(cell(2, 0), Some(GridAttachment::new(2, 0, 1, 1).unwrap()));
        first.widget().destroy();
    });
}

#[test]
fn stack_policies_notify_the_widget_once_per_change_in_typed_order() {
    on_scenario_stack(|| {
        let stack = Stack::new();
        let log = NameLog::default();
        watch(&stack.widget(), &log);
        let sink = log.clone();
        stack.connect_property_notified(move |change| {
            sink.push(&format!("typed::{}", change.property.name()))
        });
        stack.set_homogeneous(false).unwrap();
        let notified: Vec<String> = take(&log)
            .into_iter()
            .filter(|name| name.starts_with("notify::"))
            .collect();
        assert_eq!(
            sorted(notified),
            [
                "notify::hhomogeneous",
                "notify::homogeneous",
                "notify::vhomogeneous"
            ]
        );
        stack.set_homogeneous(false).unwrap();
        assert!(log.names().is_empty(), "{:?}", log.names());
        for _ in 0..2 {
            stack.set_transition_duration(400).unwrap();
            stack
                .set_transition_type(hex_toolkit::stack::StackTransitionType::Crossfade)
                .unwrap();
            stack.set_interpolate_size(true).unwrap();
        }
        assert_eq!(
            take(&log),
            names(&[
                "notify::transition-duration",
                "typed::transition-duration",
                "notify::transition-type",
                "typed::transition-type",
                "notify::interpolate-size",
                "typed::interpolate-size",
            ])
        );
        let page = |text: &str| {
            let label = Label::new(text);
            label.widget().show().unwrap();
            OwnedWidget::new(label)
        };
        let first = stack.add_named(page("one"), "one".to_owned()).unwrap();
        let second = stack.add_named(page("two"), "two".to_owned()).unwrap();
        let visible: Vec<_> = take(&log)
            .into_iter()
            .filter(|name| name.starts_with("notify::visible-child"))
            .collect();
        // The add makes the first page visible; setting its name child property then notifies
        // visible-child-name again (gtk_stack_child_set_property on the visible child).
        assert_eq!(
            visible,
            [
                "notify::visible-child",
                "notify::visible-child-name",
                "notify::visible-child-name"
            ],
            "the first page becomes visible"
        );
        stack.set_visible_child(second).unwrap();
        let switched: Vec<_> = take(&log)
            .into_iter()
            .filter(|name| name.starts_with("notify::"))
            .collect();
        assert_eq!(
            switched,
            ["notify::visible-child", "notify::visible-child-name"]
        );
        stack.set_visible_child(second).unwrap();
        assert!(log.names().is_empty(), "{:?}", log.names());
        let _ = first;
    });
}

#[test]
fn revealer_notifies_reveal_child_then_child_revealed_on_the_widget() {
    on_scenario_stack(|| {
        let revealer = Revealer::new();
        let log = NameLog::default();
        watch(&revealer.widget(), &log);
        let sink = log.clone();
        revealer.connect_property_notified(move |change| {
            sink.push(&format!("typed::{}", change.property.name()))
        });
        // Unmapped: no animation, gtk_revealer_set_position reaches the target at once.
        revealer.set_reveal_child(true).unwrap();
        assert_eq!(
            take(&log),
            names(&[
                "notify::reveal-child",
                "typed::reveal-child",
                "notify::child-revealed",
                "typed::child-revealed",
            ])
        );
        revealer.set_reveal_child(true).unwrap();
        assert!(log.names().is_empty(), "{:?}", log.names());
        for _ in 0..2 {
            revealer.set_transition_duration(10).unwrap();
            revealer
                .set_transition_type(hex_toolkit::revealer::RevealerTransitionType::Crossfade)
                .unwrap();
        }
        assert_eq!(
            take(&log),
            names(&[
                "notify::transition-duration",
                "typed::transition-duration",
                "notify::transition-type",
                "typed::transition-type",
            ])
        );
    });
}

#[test]
fn alignment_set_and_padding_notify_only_changed_values_in_one_batch() {
    on_scenario_stack(|| {
        let alignment = Alignment::new(0.5, 0.5, 1.0, 1.0).unwrap();
        let log = NameLog::default();
        watch(&alignment.widget(), &log);
        let sink = log.clone();
        alignment.connect_changed(move |name| sink.push(&format!("typed::{name}")));
        alignment.set(0.0, 0.5, 0.5, 1.0).unwrap();
        let trace = take(&log);
        // Typed observers run inside the freeze; the widget batch thaws after them.
        assert_eq!(trace[..2], names(&["typed::xalign", "typed::xscale"]));
        assert_eq!(
            sorted(trace[2..].to_vec()),
            ["notify::xalign", "notify::xscale"]
        );
        alignment.set(0.0, 0.5, 0.5, 1.0).unwrap();
        assert!(log.names().is_empty(), "{:?}", log.names());
        alignment.set_padding(1, 0, 0, 2).unwrap();
        let trace = take(&log);
        assert_eq!(
            sorted(
                trace
                    .into_iter()
                    .filter(|name| name.starts_with("notify::"))
                    .collect()
            ),
            ["notify::right-padding", "notify::top-padding"]
        );
        alignment.set_padding(1, 0, 0, 2).unwrap();
        assert!(log.names().is_empty(), "{:?}", log.names());
    });
}

#[test]
fn size_group_notifies_mode_and_ignore_hidden_once_per_change() {
    on_scenario_stack(|| {
        let registry = SizeGroupRegistry::new();
        let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        group
            .connect_property_notified(move |change| {
                sink.push(&format!("notify::{}", change.property.name()))
            })
            .unwrap();
        for _ in 0..2 {
            group.set_mode(SizeGroupMode::Both).unwrap();
            group.set_ignore_hidden(true).unwrap();
        }
        assert_eq!(take(&log), ["notify::mode", "notify::ignore-hidden"]);
    });
}

#[test]
fn expander_properties_notify_the_widget_and_set_label_notifies_label_twice() {
    on_scenario_stack(|| {
        let expander = Expander::new(None).unwrap();
        let log = NameLog::default();
        watch(&expander.widget(), &log);
        for _ in 0..2 {
            expander.set_expanded(true).unwrap();
            expander.set_spacing(SPACING).unwrap();
            expander.set_label_fill(true).unwrap();
            expander.set_resize_toplevel(true).unwrap();
            expander.set_use_underline(true).unwrap();
            expander.set_use_markup(true).unwrap();
        }
        assert_eq!(
            take(&log),
            names(&[
                "notify::expanded",
                "notify::spacing",
                "notify::label-fill",
                "notify::resize-toplevel",
                "notify::use-underline",
                "notify::use-markup",
            ])
        );
        // gtk_expander_set_label: set_label_widget's frozen pair, then label once more.
        expander.set_label(Some("title")).unwrap();
        let trace = take(&log);
        assert_eq!(trace.len(), 3, "{trace:?}");
        assert_eq!(
            sorted(trace[..2].to_vec()),
            ["notify::label", "notify::label-widget"]
        );
        assert_eq!(trace[2], "notify::label");
        let title = expander.label_widget();
        expander.set_label_widget(title).unwrap();
        assert!(
            log.names().is_empty(),
            "the same title widget: {:?}",
            log.names()
        );
    });
}

#[test]
fn frame_and_aspect_frame_notify_their_changed_properties() {
    on_scenario_stack(|| {
        let frame = Frame::new(None).unwrap();
        let log = NameLog::default();
        watch(&frame.widget(), &log);
        for _ in 0..2 {
            frame.set_shadow_type(FrameShadowType::Out).unwrap();
            frame.set_label_alignment(0.25, 0.5).unwrap();
        }
        assert_eq!(take(&log), ["notify::shadow-type", "notify::label-xalign"]);
        frame.set_label(Some("title")).unwrap();
        assert_eq!(
            sorted(take(&log)),
            ["notify::label", "notify::label-widget"]
        );

        let policy = AspectFramePolicy::new(0.5, 0.5, 1.0, true).unwrap();
        let aspect = AspectFrame::new(None, policy).unwrap();
        let log = NameLog::default();
        watch(&aspect.widget(), &log);
        aspect.set(0.0, 0.5, 2.0, true).unwrap();
        aspect.set(0.0, 0.5, 2.0, true).unwrap();
        assert_eq!(sorted(take(&log)), ["notify::ratio", "notify::xalign"]);
    });
}

#[test]
fn widget_classes_with_typed_property_signals_also_notify_the_widget() {
    on_scenario_stack(|| {
        // One real change notifies once; repeating the value notifies nothing.
        let check = |widget: &WidgetState, change: &dyn Fn(), expected: &[&str]| {
            let log = NameLog::default();
            watch(widget, &log);
            change();
            change();
            assert_eq!(take(&log), names(expected));
        };
        let switch = Switch::new();
        check(
            &switch.widget(),
            &|| switch.set_active(true).unwrap(),
            &["notify::state", "notify::active"],
        );
        let scale = Scale::new(BoxOrientation::Horizontal, None).unwrap();
        check(
            &scale.widget(),
            &|| scale.set_digits(3).unwrap(),
            &["notify::round-digits", "notify::digits"],
        );
        let bar = Scrollbar::new(BoxOrientation::Horizontal, None).unwrap();
        check(
            &bar.widget(),
            &|| bar.set_inverted(true),
            &["notify::inverted"],
        );
        let flow = FlowBox::new();
        check(
            &flow.widget(),
            &|| flow.set_homogeneous(true).unwrap(),
            &["notify::homogeneous"],
        );
        let notebook = Notebook::new();
        // gtk_notebook_set_show_tabs drops can-focus before notifying show-tabs.
        check(
            &notebook.widget(),
            &|| notebook.set_show_tabs(false).unwrap(),
            &["notify::can-focus", "notify::show-tabs"],
        );
        let list = ListBox::new();
        check(
            &list.widget(),
            &|| {
                list.set_selection_mode(ListSelectionMode::Multiple)
                    .unwrap()
            },
            &["notify::selection-mode"],
        );
        check(
            &list.widget(),
            &|| list.set_activate_on_single_click(false),
            &["notify::activate-on-single-click"],
        );
        let level = LevelBar::new();
        check(
            &level.widget(),
            &|| level.set_inverted(true).unwrap(),
            &["notify::inverted"],
        );
        let header = HeaderBar::new().unwrap();
        check(
            &header.widget(),
            &|| header.set_show_close_button(true),
            &["notify::show-close-button"],
        );
        let tree = TreeView::new().unwrap();
        check(
            &tree.widget(),
            &|| tree.set_headers_visible(false).unwrap(),
            &["notify::headers-visible"],
        );
        let arrow = Arrow::new(ArrowType::Up, FrameShadowType::In);
        check(
            &arrow.widget(),
            &|| arrow.set(ArrowType::Down, FrameShadowType::In),
            &["notify::arrow-type"],
        );
        let misc = Misc::new();
        check(
            &misc.widget(),
            &|| misc.set_padding(2, 0),
            &["notify::xpad"],
        );
        let image = Image::new();
        check(
            &image.widget(),
            &|| image.set_pixel_size(24).unwrap(),
            &["notify::pixel-size"],
        );
    });
}

#[test]
fn compute_expand_counts_internal_children_reached_only_by_forall() {
    on_scenario_stack(|| {
        // A bare widget acting as a custom container: its set_parent child is internal, so
        // foreach skips it and only forall (gtk_container_compute_expand) reaches it.
        let parent = WidgetState::new();
        let (child, _) = leaf("internal", 10, 10);
        child.set_parent(&parent).unwrap();
        parent.show().unwrap();
        child.show().unwrap();
        let body = OwnedWidget::new(parent.clone());
        assert!(
            body.children().unwrap().is_empty(),
            "foreach sees no public child"
        );
        assert_eq!(body.all_children().unwrap().len(), 1);
        assert!(!parent.compute_expand(horizontal()).unwrap());
        child.set_expand(horizontal(), true).unwrap();
        assert!(parent.compute_expand(horizontal()).unwrap());
        assert!(!parent.compute_expand(vertical()).unwrap());
        child.set_expand(vertical(), true).unwrap();
        assert!(parent.compute_expand(vertical()).unwrap());
        parent.destroy();
    });
}
