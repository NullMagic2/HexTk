//! Module: hex_toolkit.tests.verify_smoke.s03.containers
//! Purpose: Smoke Frame, AspectFrame, Grid, Table, HandleBox, HeaderBar and InfoBar.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle with labels as children;
//! notify names come from each class's own change signal or from the widget notify signal
//! when the class notifies through its base state.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::dialog::ResponseId;
use hex_toolkit::frame::{
    AspectFrame, AspectFramePolicy, Frame, FrameChangeKind, FramePropertyValue, FrameShadowType,
    FrameSlot,
};
use hex_toolkit::grid::{
    Grid, GridAttachment, GridBaselinePosition, GridProperty, GridPropertyValue, GridSide,
    MAX_GRID_SPACING, Table, TablePacking, TableProperty, TableValue,
};
use hex_toolkit::handle_box::{HandleBox, HandleBoxPosition, HandleBoxProperty, HandleBoxValue};
use hex_toolkit::header_bar::{
    DEFAULT_HEADER_BAR_SPACING, HeaderBar, HeaderBarProperty, HeaderBarPropertyValue,
};
use hex_toolkit::info_bar::{InfoBar, InfoBarMessageType};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LABEL_ALIGN: (f32, f32) = (0.25, 0.75);
const ASPECT_RATIO: f32 = 2.0;
const GRID_SPACING: u32 = 4;
const BASELINE_ROW: i32 = 1;
const TABLE_SIZE: (u32, u32) = (2, 3);
const TABLE_SPACING: u16 = 5;
const TABLE_RESIZED: u32 = 4;
const HEADER_SPACING: u32 = 10;
const HEADER_LAYOUT: &str = "menu:close";
const CUSTOM_RESPONSE: ResponseId = ResponseId::new(5);

fn label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn shown(object: impl WidgetObject + 'static) -> OwnedWidget {
    let owned = OwnedWidget::new(object);
    owned.widget_state().show().unwrap();
    owned
}

fn frame_log(frame: &Frame) -> Rc<RefCell<Vec<FrameChangeKind>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    frame.connect_changed(move |kind| sink.borrow_mut().push(*kind));
    log
}

fn count(log: &Rc<RefCell<Vec<FrameChangeKind>>>, kind: FrameChangeKind) -> usize {
    log.borrow().iter().filter(|seen| **seen == kind).count()
}

#[test]
fn frame_defaults_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let frame = Frame::new(Some("Title")).unwrap();
        assert_eq!(frame.label().as_deref(), Some("Title"));
        assert!(frame.get_label_widget().is_some());
        assert_eq!(frame.label_alignment().x(), 0.0);
        assert_eq!(frame.label_alignment().y(), 0.5);
        assert_eq!(frame.shadow_type(), FrameShadowType::EtchedIn);
        assert!(frame.aspect_policy().is_none());
        let bare = Frame::new(None).unwrap();
        assert!(bare.label().is_none() && bare.get_label_widget().is_none());

        let log = frame_log(&frame);
        let shadows = Rc::new(Cell::new(0));
        let counter = shadows.clone();
        frame.connect_shadow_notify(move |_| counter.set(counter.get() + 1));
        for _ in 0..2 {
            frame
                .set_label_alignment(LABEL_ALIGN.0, LABEL_ALIGN.1)
                .unwrap();
            frame.set_shadow_type(FrameShadowType::Out).unwrap();
        }
        assert_eq!(frame.label_alignment().x(), LABEL_ALIGN.0);
        assert_eq!(frame.label_alignment().y(), LABEL_ALIGN.1);
        assert_eq!(frame.shadow_type(), FrameShadowType::Out);
        assert_eq!(count(&log, FrameChangeKind::LabelAlignment), 1);
        assert_eq!(count(&log, FrameChangeKind::Shadow), 1);
        assert_eq!(shadows.get(), 1);

        frame.set_label_alignment(-1.0, 2.0).unwrap();
        assert_eq!(frame.label_alignment().x(), 0.0, "clamped like GTK");
        assert_eq!(frame.label_alignment().y(), 1.0);
        assert!(frame.set_label_alignment(f32::NAN, 0.0).is_err());
        assert!(matches!(
            frame.get_property("shadow-type"),
            Ok(FramePropertyValue::Shadow(FrameShadowType::Out))
        ));
        frame
            .set_property("label-xalign", FramePropertyValue::Fraction(LABEL_ALIGN.0))
            .unwrap();
        assert!(matches!(
            frame.get_property("label-xalign"),
            Ok(FramePropertyValue::Fraction(x)) if x == LABEL_ALIGN.0
        ));
        assert!(frame.get_property("missing").is_err());

        frame.set_label(Some("Renamed")).unwrap();
        assert_eq!(frame.label().as_deref(), Some("Renamed"));
        let title = label("custom");
        frame.set_label_widget(Some(title.clone())).unwrap();
        assert!(
            frame
                .get_label_widget()
                .is_some_and(|current| same_widget(&current.widget_state(), &title.widget_state()))
        );
        assert!(frame.label().is_some(), "a Label body reports its text");
        frame.set_label(None).unwrap();
        assert!(frame.get_label_widget().is_none());
        frame.set_content(Some(label("content"))).unwrap();
        let content = frame.child(FrameSlot::Content).expect("content slot");
        frame.remove(content.id).unwrap();
        assert!(frame.child(FrameSlot::Content).is_none());
        assert!(frame.remove(content.id).is_err(), "an id is removed once");
        frame.set_content(Some(label("content"))).unwrap();
        frame.set_label(Some("Title")).unwrap();

        OffscreenHost::cycle(&shown(frame.clone()));
        assert!(frame.snapshot().children.iter().all(Option::is_none));
        assert_eq!(frame.shadow_type(), FrameShadowType::Out);
        assert!(frame.set_shadow_type(FrameShadowType::In).is_err());
    });
}

#[test]
fn aspect_frame_policy_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let default = AspectFramePolicy::default();
        assert_eq!((default.x(), default.y()), (0.5, 0.5));
        assert_eq!(default.ratio(), 1.0);
        assert!(default.obey_child());
        let aspect = AspectFrame::new(Some("Aspect"), default).unwrap();
        assert_eq!(aspect.policy(), default);
        assert_eq!(aspect.frame().label().as_deref(), Some("Aspect"));
        assert!(AspectFramePolicy::new(0.0, 0.0, f32::INFINITY, false).is_err());
        let clamped = AspectFramePolicy::new(-1.0, 2.0, 0.0, false).unwrap();
        assert_eq!((clamped.x(), clamped.y()), (0.0, 1.0));
        assert!(clamped.ratio() > 0.0, "ratio clamps to GTK's minimum");

        let log = frame_log(&aspect.frame());
        for _ in 0..2 {
            aspect.set(0.0, 1.0, ASPECT_RATIO, false).unwrap();
        }
        assert_eq!(count(&log, FrameChangeKind::Aspect), 1);
        let policy = aspect.policy();
        assert_eq!((policy.x(), policy.y()), (0.0, 1.0));
        assert_eq!(policy.ratio(), ASPECT_RATIO);
        assert!(!policy.obey_child());
        assert!(matches!(
            aspect.get_property("ratio"),
            Ok(FramePropertyValue::Fraction(ratio)) if ratio == ASPECT_RATIO
        ));
        aspect
            .set_property("obey-child", FramePropertyValue::Bool(true))
            .unwrap();
        aspect
            .set_property("xalign", FramePropertyValue::Fraction(0.5))
            .unwrap();
        aspect
            .set_property("yalign", FramePropertyValue::Fraction(0.5))
            .unwrap();
        assert!(matches!(
            aspect.get_property("obey-child"),
            Ok(FramePropertyValue::Bool(true))
        ));
        assert!(matches!(
            aspect.get_property("xalign"),
            Ok(FramePropertyValue::Fraction(x)) if x == 0.5
        ));
        assert!(
            aspect
                .set_property("ratio", FramePropertyValue::Bool(true))
                .is_err()
        );
        assert_eq!(count(&log, FrameChangeKind::Aspect), 4);

        aspect.frame().set_content(Some(label("inside"))).unwrap();
        OffscreenHost::cycle(&shown(aspect.clone()));
        assert_eq!(aspect.policy().ratio(), ASPECT_RATIO);
        assert!(aspect.set(0.5, 0.5, 1.0, true).is_err(), "destroyed");
    });
}

#[test]
fn grid_attach_lines_and_properties() {
    on_scenario_stack(|| {
        let grid = Grid::new();
        assert_eq!(grid.row_spacing(), 0);
        assert_eq!(grid.column_spacing(), 0);
        assert!(!grid.row_homogeneous() && !grid.column_homogeneous());
        assert_eq!(grid.baseline_row(), 0);
        assert_eq!(grid.row_baseline_position(0), GridBaselinePosition::Center);

        let log = NameLog::default();
        let sink = log.clone();
        grid.connect_property_notify(move |change| {
            sink.push(match change.property {
                GridProperty::BaselineRow => "baseline-row",
                GridProperty::ColumnHomogeneous => "column-homogeneous",
                GridProperty::ColumnSpacing => "column-spacing",
                GridProperty::RowHomogeneous => "row-homogeneous",
                GridProperty::RowSpacing => "row-spacing",
                GridProperty::Orientation => "orientation",
            })
        });
        for _ in 0..2 {
            grid.set_row_spacing(GRID_SPACING).unwrap();
            grid.set_column_spacing(GRID_SPACING).unwrap();
            grid.set_row_homogeneous(true);
            grid.set_column_homogeneous(true);
            grid.set_baseline_row(BASELINE_ROW);
        }
        for name in [
            "row-spacing",
            "column-spacing",
            "row-homogeneous",
            "column-homogeneous",
            "baseline-row",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(grid.row_spacing(), GRID_SPACING);
        assert_eq!(grid.column_spacing(), GRID_SPACING);
        assert!(grid.row_homogeneous() && grid.column_homogeneous());
        assert_eq!(grid.baseline_row(), BASELINE_ROW);
        assert!(grid.set_row_spacing(MAX_GRID_SPACING + 1).is_err());
        assert_eq!(
            grid.property(GridProperty::RowSpacing),
            GridPropertyValue::Spacing(GRID_SPACING)
        );
        grid.set_property(
            GridProperty::RowHomogeneous,
            GridPropertyValue::Homogeneous(false),
        )
        .unwrap();
        assert!(!grid.row_homogeneous());
        assert!(
            grid.set_property(GridProperty::RowSpacing, GridPropertyValue::Row(0))
                .is_err()
        );
        grid.set_row_baseline_position(0, GridBaselinePosition::Bottom);
        assert_eq!(grid.row_baseline_position(0), GridBaselinePosition::Bottom);

        assert!(GridAttachment::new(0, 0, 0, 1).is_err(), "empty span");
        let first = label("first");
        let first_id = grid
            .attach_object(first.clone(), GridAttachment::new(0, 0, 1, 1).unwrap())
            .unwrap();
        let second = label("second");
        let second_id = grid
            .attach_object_next_to(second.clone(), Some(first_id), GridSide::Right, 1, 1)
            .unwrap();
        assert_eq!(grid.child(second_id).unwrap().attachment.left(), 1);
        assert!(
            grid.get_child_at(1, 0)
                .is_some_and(|child| same_widget(&child.widget, &second.widget_state()))
        );
        assert!(grid.get_child_at(5, 5).is_none());
        let third = label("third");
        grid.attach_next_to(third.widget_state(), None, GridSide::Bottom, 2, 1)
            .unwrap();
        assert!(grid.get_child_at(0, 1).is_some(), "edge attach below");

        grid.insert_row(0).unwrap();
        assert_eq!(grid.child(first_id).unwrap().attachment.top(), 1);
        grid.insert_column(0).unwrap();
        assert_eq!(grid.child(first_id).unwrap().attachment.left(), 1);
        grid.insert_next_to(first_id, GridSide::Left).unwrap();
        assert_eq!(grid.child(first_id).unwrap().attachment.left(), 2);
        grid.remove_column(0).unwrap();
        grid.remove_row(0).unwrap();
        assert_eq!(grid.child(first_id).unwrap().attachment.top(), 0);
        assert_eq!(grid.child(first_id).unwrap().attachment.left(), 1);
        grid.remove(second_id).unwrap();
        assert!(grid.remove(second_id).is_err());

        OffscreenHost::cycle(&shown(grid.clone()));
        assert_eq!(grid.row_spacing(), GRID_SPACING, "getters after destroy");
    });
}

#[test]
fn table_size_spacing_attach_and_lifecycle() {
    on_scenario_stack(|| {
        let table = Table::new(TABLE_SIZE.0, TABLE_SIZE.1, false).unwrap();
        assert_eq!(table.get_size(), TABLE_SIZE);
        assert!(!table.get_homogeneous());
        assert_eq!(table.get_default_row_spacing(), 0);
        assert_eq!(table.get_default_col_spacing(), 0);
        assert_eq!(Table::new(0, 0, true).unwrap().get_size(), (1, 1));
        assert!(Table::new(u32::MAX, 1, false).is_err());

        let log = NameLog::watch_widget(&table.widget());
        table.set_homogeneous(true).unwrap();
        table.set_homogeneous(true).unwrap();
        assert_eq!(log.count("homogeneous"), 1);
        table.set_row_spacings(TABLE_SPACING).unwrap();
        table.set_col_spacings(TABLE_SPACING).unwrap();
        assert_eq!(log.count("row-spacing"), 1);
        assert_eq!(log.count("column-spacing"), 1);
        assert_eq!(table.get_default_row_spacing(), TABLE_SPACING);
        assert_eq!(table.get_row_spacing(0).unwrap(), TABLE_SPACING);
        assert_eq!(table.get_col_spacing(2).unwrap(), TABLE_SPACING);
        assert!(
            table.get_row_spacing(TABLE_SIZE.0 - 1).is_err(),
            "the last row has no spacing"
        );
        assert!(table.get_col_spacing(TABLE_SIZE.1).is_err());
        table.set_row_spacing(0, 1).unwrap();
        table.set_col_spacing(1, 2).unwrap();
        assert_eq!(table.get_row_spacing(0).unwrap(), 1);
        assert_eq!(table.get_col_spacing(1).unwrap(), 2);
        assert!(table.set_row_spacing(TABLE_SIZE.0 + 1, 1).is_err());
        assert_eq!(
            table.property(TableProperty::RowSpacing),
            TableValue::Spacing(TABLE_SPACING)
        );

        log.clear();
        table.resize(TABLE_RESIZED, TABLE_RESIZED).unwrap();
        assert_eq!(table.get_size(), (TABLE_RESIZED, TABLE_RESIZED));
        assert_eq!(log.count("n-rows"), 1);
        assert_eq!(log.count("n-columns"), 1);
        assert!(table.resize(0, 1).is_err());
        table
            .set_property(TableProperty::Rows, TableValue::Count(TABLE_SIZE.0))
            .unwrap();
        assert_eq!(table.get_size().0, TABLE_SIZE.0);

        let packing = TablePacking {
            horizontal_padding: TABLE_SPACING,
            ..TablePacking::default()
        };
        let packed = table.attach(label("packed"), 1, 2, 1, 2, packing).unwrap();
        assert_eq!(table.get_size(), (TABLE_SIZE.0, TABLE_RESIZED));
        table.remove(packed).unwrap();
        let first = table.attach_defaults(label("a"), 0, 1, 0, 1).unwrap();
        let wide = table.attach_defaults(label("wide"), 0, 6, 0, 1).unwrap();
        assert_eq!(table.get_size().1, 6, "attach grows the table");
        assert!(
            table.attach_defaults(label("bad"), 1, 1, 0, 1).is_err(),
            "empty range"
        );
        table.remove(wide).unwrap();
        assert!(table.remove(wide).is_err());
        assert!(table.remove(first).is_ok());
        table.attach_defaults(label("b"), 0, 1, 0, 1).unwrap();

        OffscreenHost::cycle(&shown(table.clone()));
        assert!(table.get_homogeneous(), "getters after destroy");
    });
}

#[test]
fn handle_box_properties_child_and_lifecycle() {
    on_scenario_stack(|| {
        let handle = HandleBox::new().unwrap();
        assert!(!handle.get_child_detached());
        assert_eq!(handle.get_handle_position(), HandleBoxPosition::Left);
        assert_eq!(handle.get_shadow_type(), FrameShadowType::Out);
        assert!(handle.get_snap_edge().is_none());
        assert_eq!(
            handle.get_property(HandleBoxProperty::SnapEdgeSet),
            HandleBoxValue::Boolean(false)
        );
        assert!(handle.child().is_none());

        let log = NameLog::watch_widget(&handle.widget());
        for _ in 0..2 {
            handle.set_handle_position(HandleBoxPosition::Top).unwrap();
            handle.set_shadow_type(FrameShadowType::In).unwrap();
            handle.set_snap_edge(Some(HandleBoxPosition::Bottom));
        }
        assert_eq!(handle.get_handle_position(), HandleBoxPosition::Top);
        assert_eq!(handle.get_shadow_type(), FrameShadowType::In);
        assert_eq!(handle.get_snap_edge(), Some(HandleBoxPosition::Bottom));
        for name in [
            "handle-position",
            "shadow-type",
            "snap-edge",
            "snap-edge-set",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(
            handle.get_property(HandleBoxProperty::SnapEdgeSet),
            HandleBoxValue::Boolean(true)
        );
        handle
            .set_property(
                HandleBoxProperty::SnapEdgeSet,
                HandleBoxValue::Boolean(false),
            )
            .unwrap();
        assert!(handle.get_snap_edge().is_none());
        assert!(
            handle
                .set_property(
                    HandleBoxProperty::ChildDetached,
                    HandleBoxValue::Boolean(true)
                )
                .is_err(),
            "child-detached is read-only"
        );

        let child = label("docked");
        handle.add(&child).unwrap();
        assert!(
            handle.add(&label("second")).is_err(),
            "a bin holds one child"
        );
        handle.remove(&child).unwrap();
        assert!(handle.child().is_none());
        handle.add(&child).unwrap();

        OffscreenHost::cycle(&shown(handle.clone()));
        assert!(handle.child().is_none(), "destroy releases the child");
        assert!(!handle.get_child_detached(), "getters after destroy");
    });
}

#[test]
fn header_bar_defaults_round_trips_and_packing() {
    on_scenario_stack(|| {
        let bar = HeaderBar::new().unwrap();
        assert!(bar.title().is_none() && bar.subtitle().is_none());
        assert!(bar.has_subtitle());
        assert!(bar.custom_title().is_none());
        assert_eq!(bar.spacing(), DEFAULT_HEADER_BAR_SPACING);
        assert!(!bar.show_close_button());
        assert!(bar.decoration_layout().is_none());
        assert!(!bar.decoration_layout_set());

        let log = NameLog::default();
        let sink = log.clone();
        bar.connect_property_notify(move |change| {
            sink.push(match change.property {
                HeaderBarProperty::CustomTitle => "custom-title",
                HeaderBarProperty::DecorationLayout => "decoration-layout",
                HeaderBarProperty::DecorationLayoutSet => "decoration-layout-set",
                HeaderBarProperty::HasSubtitle => "has-subtitle",
                HeaderBarProperty::ShowCloseButton => "show-close-button",
                HeaderBarProperty::Spacing => "spacing",
                HeaderBarProperty::Title => "title",
                HeaderBarProperty::Subtitle => "subtitle",
            })
        });
        for _ in 0..2 {
            bar.set_has_subtitle(false).unwrap();
            bar.set_spacing(HEADER_SPACING).unwrap();
            bar.set_show_close_button(true);
        }
        assert!(!bar.has_subtitle());
        assert_eq!(bar.spacing(), HEADER_SPACING);
        assert!(bar.show_close_button());
        for name in ["has-subtitle", "spacing", "show-close-button"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        bar.set_title(Some("Title")).unwrap();
        bar.set_title(Some("Title")).unwrap();
        assert_eq!(log.count("title"), 2, "GTK notifies title unconditionally");
        bar.set_subtitle(Some("Sub")).unwrap();
        assert_eq!(bar.title().as_deref(), Some("Title"));
        assert_eq!(bar.subtitle().as_deref(), Some("Sub"));
        bar.set_decoration_layout(Some(HEADER_LAYOUT));
        assert_eq!(bar.decoration_layout().as_deref(), Some(HEADER_LAYOUT));
        assert!(bar.decoration_layout_set());
        assert_eq!(log.count("decoration-layout"), 1);
        assert_eq!(log.count("decoration-layout-set"), 1);
        assert!(matches!(
            bar.property(HeaderBarProperty::Spacing),
            HeaderBarPropertyValue::Spacing(HEADER_SPACING)
        ));
        assert!(
            bar.set_property(
                HeaderBarProperty::Spacing,
                HeaderBarPropertyValue::Bool(true)
            )
            .is_err()
        );
        bar.set_title(None).unwrap();
        assert!(bar.title().is_none());

        let start = label("start");
        let start_id = bar.pack_start(&start).unwrap();
        bar.pack_end(&label("end")).unwrap();
        assert!(bar.pack_start(&start).is_err(), "a child is packed once");
        let custom = label("custom");
        bar.set_custom_title(Some(&custom)).unwrap();
        assert!(
            bar.custom_title()
                .is_some_and(|title| same_widget(&title.widget_state(), &custom.widget_state()))
        );
        assert_eq!(log.count("custom-title"), 1);
        bar.set_custom_title(None).unwrap();
        assert!(bar.custom_title().is_none());
        bar.remove(start_id).unwrap();
        assert!(bar.remove(start_id).is_err());

        OffscreenHost::cycle(&shown(bar.clone()));
        assert_eq!(bar.spacing(), HEADER_SPACING, "getters after destroy");
        assert!(bar.set_title(Some("late")).is_err());
    });
}

#[test]
fn info_bar_defaults_buttons_responses_and_lifecycle() {
    on_scenario_stack(|| {
        let bar = InfoBar::new().unwrap();
        assert_eq!(bar.get_message_type(), InfoBarMessageType::Info);
        assert!(!bar.get_show_close_button());
        assert!(bar.get_revealed());
        assert!(bar.action_widgets().is_empty());

        let log = NameLog::watch_widget(&bar.widget());
        for _ in 0..2 {
            bar.set_message_type(InfoBarMessageType::Error).unwrap();
            bar.set_show_close_button(true).unwrap();
            bar.set_revealed(false).unwrap();
        }
        assert_eq!(bar.get_message_type(), InfoBarMessageType::Error);
        assert!(bar.get_show_close_button());
        assert!(!bar.get_revealed());
        for name in ["message-type", "show-close-button", "revealed"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        bar.set_revealed(true).unwrap();

        let (_, ok) = bar.add_button("_OK", ResponseId::OK).unwrap();
        assert!(ok.widget().is_visible(), "added buttons are shown");
        assert!(bar.add_button("bad\0label", ResponseId::OK).is_err());
        let custom = label("custom action");
        bar.add_action_widget(custom, CUSTOM_RESPONSE).unwrap();
        bar.add_buttons(&[("_Cancel", ResponseId::CANCEL)]).unwrap();
        assert_eq!(bar.action_widgets().len(), 3);
        bar.set_response_sensitive(ResponseId::OK, false).unwrap();
        assert!(!ok.widget().is_sensitive());
        bar.set_default_response(ResponseId::OK).unwrap();
        assert_eq!(bar.get_default_response(), ResponseId::OK);
        bar.get_content_area()
            .pack_start(label("message"), true, true, 0)
            .unwrap();
        assert_eq!(bar.get_content_area().snapshot().children.len(), 1);
        assert!(!bar.get_action_area().snapshot().children.is_empty());

        let responses = Rc::new(RefCell::new(Vec::new()));
        let sink = responses.clone();
        bar.connect_response(move |response| sink.borrow_mut().push(response.response));
        let closes = Rc::new(Cell::new(0));
        let counter = closes.clone();
        bar.connect_close(move |_| counter.set(counter.get() + 1));
        bar.response(CUSTOM_RESPONSE).unwrap();
        bar.close().unwrap();
        assert_eq!(closes.get(), 1);
        assert_eq!(*responses.borrow(), [CUSTOM_RESPONSE, ResponseId::CANCEL]);

        let with_buttons =
            InfoBar::new_with_buttons(&[("_Yes", ResponseId::YES), ("_No", ResponseId::NO)])
                .unwrap();
        assert_eq!(with_buttons.action_widgets().len(), 2);
        assert!(
            InfoBar::new_with_buttons(&[])
                .unwrap()
                .action_widgets()
                .is_empty()
        );

        OffscreenHost::cycle(&shown(bar.clone()));
        assert_eq!(bar.get_message_type(), InfoBarMessageType::Error);
    });
}
