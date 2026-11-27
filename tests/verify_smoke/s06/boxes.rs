//! Module: hex_toolkit.tests.verify_smoke.s06.boxes
//! Purpose: Smoke Box, HBox, VBox, the Bin child accessor, Border and Requisition.
//! Created: 2026-11-16
//! Architecture: Boxes run the shared offscreen host lifecycle and report notifications through
//! widget notify; a mapped child is removed inside the offscreen host. Bin is reached through
//! its concrete implementations; Border and Requisition are plain values.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::alignment::Alignment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::frame::{Frame, FrameSlot};
use hex_toolkit::viewport::Viewport;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::{
    WidgetBox, WidgetBoxBaselinePosition, WidgetBoxError, WidgetBoxPack, WidgetBoxPacking,
    WidgetBoxProperty, WidgetBoxPropertyValue,
};
use hex_toolkit::widget_layout::{Border, Requisition};
use hex_toolkit::widget_object::{Bin, OwnedWidget};

const BOX_SPACING: i16 = 6;
const LEGACY_SPACING: i32 = 4;
const CHILD_PADDING: u16 = 3;
const BORDER_SIDES: (i16, i16, i16, i16) = (1, -2, 3, 4);
const REQUISITION_SIZE: (i32, i32) = (-1, 40);

fn shown_label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn child_names(widget_box: &WidgetBox) -> Vec<String> {
    widget_box
        .snapshot()
        .children
        .iter()
        .map(|child| child.widget.get_name().to_string())
        .collect()
}

#[test]
fn box_defaults_round_trips_and_notifications() {
    on_scenario_stack(|| {
        let widget_box = WidgetBox::new(BoxOrientation::Horizontal, 0);
        assert_eq!(widget_box.orientation(), BoxOrientation::Horizontal);
        assert_eq!(widget_box.spacing(), 0);
        assert!(!widget_box.homogeneous());
        assert_eq!(
            widget_box.baseline_position(),
            WidgetBoxBaselinePosition::Center
        );
        assert!(widget_box.center_widget().is_none());
        assert_eq!(&*widget_box.widget().get_name(), "GtkBox");

        let notify = NameLog::watch_widget(&widget_box.widget());
        for _ in 0..2 {
            widget_box.set_spacing(BOX_SPACING).unwrap();
            widget_box.set_homogeneous(true).unwrap();
            widget_box
                .set_baseline_position(WidgetBoxBaselinePosition::Bottom)
                .unwrap();
            widget_box
                .set_orientation(BoxOrientation::Vertical)
                .unwrap();
        }
        assert_eq!(widget_box.spacing(), BOX_SPACING);
        assert!(widget_box.homogeneous());
        assert_eq!(
            widget_box.baseline_position(),
            WidgetBoxBaselinePosition::Bottom
        );
        assert_eq!(widget_box.orientation(), BoxOrientation::Vertical);
        for name in ["spacing", "homogeneous", "baseline-position", "orientation"] {
            assert_eq!(notify.count(name), 1, "{name}");
        }
        assert_eq!(
            widget_box.property(WidgetBoxProperty::Spacing),
            WidgetBoxPropertyValue::Spacing(i32::from(BOX_SPACING))
        );
        widget_box
            .set_property(
                WidgetBoxProperty::Spacing,
                WidgetBoxPropertyValue::Spacing(-1),
            )
            .unwrap();
        assert_eq!(widget_box.spacing(), 0, "the spacing property minimum is 0");
        assert!(matches!(
            widget_box.set_property(
                WidgetBoxProperty::Homogeneous,
                WidgetBoxPropertyValue::Spacing(1)
            ),
            Err(WidgetBoxError::WrongProperty)
        ));
        widget_box
            .set_property(
                WidgetBoxProperty::BaselinePosition,
                WidgetBoxPropertyValue::BaselinePosition(WidgetBoxBaselinePosition::Top),
            )
            .unwrap();
        assert_eq!(
            widget_box.property(WidgetBoxProperty::BaselinePosition),
            WidgetBoxPropertyValue::BaselinePosition(WidgetBoxBaselinePosition::Top)
        );

        let negative = WidgetBox::new_with_spacing(BoxOrientation::Vertical, -LEGACY_SPACING)
            .expect("negative spacing is refused, not fatal");
        assert_eq!(negative.spacing(), 0);
        assert_eq!(negative.orientation(), BoxOrientation::Vertical);
    });
}

#[test]
fn box_packing_center_reorder_and_offscreen_lifecycle() {
    on_scenario_stack(|| {
        let widget_box = WidgetBox::new(BoxOrientation::Horizontal, BOX_SPACING);
        let first = shown_label("First");
        first.widget_state().set_name(Some("first")).unwrap();
        let second = shown_label("Second");
        second.widget_state().set_name(Some("second")).unwrap();
        let start = widget_box
            .pack_start(first, true, false, CHILD_PADDING)
            .unwrap();
        let end = widget_box.pack_end(second, false, true, 0).unwrap();
        assert_eq!(
            widget_box.query_child_packing(start).unwrap(),
            WidgetBoxPacking {
                expand: true,
                fill: false,
                padding: CHILD_PADDING,
                pack: WidgetBoxPack::Start,
            }
        );
        assert_eq!(
            widget_box.query_child_packing(end).unwrap().pack,
            WidgetBoxPack::End
        );
        let added = widget_box.add(shown_label("Added")).unwrap();
        assert_eq!(
            widget_box.query_child_packing(added).unwrap(),
            WidgetBoxPacking::default(),
            "GtkBox add packs start without expanding, filling"
        );
        widget_box
            .set_child_packing(
                added,
                WidgetBoxPacking {
                    expand: true,
                    fill: true,
                    padding: 1,
                    pack: WidgetBoxPack::End,
                },
            )
            .unwrap();
        assert!(widget_box.query_child_packing(added).unwrap().expand);

        widget_box.reorder_child(end, 0).unwrap();
        assert_eq!(child_names(&widget_box)[..2], ["second", "first"]);
        widget_box.reorder_child(end, -1).unwrap();
        assert_eq!(
            child_names(&widget_box).last().map(String::as_str),
            Some("second"),
            "a negative position appends"
        );

        let center = shown_label("Center");
        let center_id = widget_box.set_center_widget(Some(&center)).unwrap();
        assert!(center_id.is_some() && widget_box.center_widget().is_some());
        assert!(
            widget_box
                .center_widget()
                .unwrap()
                .shares_object_with(&center)
        );
        widget_box.set_center_widget(None).unwrap();
        assert!(widget_box.center_widget().is_none());
        assert!(center.widget_state().container_parent().is_none());
        assert_eq!(widget_box.snapshot().children.len(), 3);

        let owned = OwnedWidget::new(widget_box.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        let children = widget_box.snapshot().children;
        assert!(children.iter().all(|child| child.widget.get_mapped()));
        let removed = children[0].widget.clone();
        widget_box.remove(children[0].id).unwrap();
        assert!(!removed.get_mapped() && !removed.get_realized());
        assert!(matches!(
            widget_box.remove(children[0].id),
            Err(WidgetBoxError::MissingChild)
        ));
        host.unmap_and_destroy(&owned);
        assert!(widget_box.snapshot().children.is_empty());
        let _ = (widget_box.spacing(), widget_box.homogeneous());
    });
}

#[test]
fn hbox_and_vbox_constructors_expand_added_children() {
    on_scenario_stack(|| {
        let hbox = WidgetBox::horizontal(true, LEGACY_SPACING).unwrap();
        assert_eq!(hbox.orientation(), BoxOrientation::Horizontal);
        assert!(hbox.homogeneous());
        assert_eq!(hbox.spacing(), LEGACY_SPACING as i16);
        assert_eq!(&*hbox.widget().get_name(), "GtkHBox");
        let vbox = WidgetBox::vertical(false, 0).unwrap();
        assert_eq!(vbox.orientation(), BoxOrientation::Vertical);
        assert!(!vbox.homogeneous());
        assert_eq!(vbox.spacing(), 0);
        assert_eq!(&*vbox.widget().get_name(), "GtkVBox");
        let clamped = WidgetBox::horizontal(false, -LEGACY_SPACING).unwrap();
        assert_eq!(clamped.spacing(), 0);
        let clamped = WidgetBox::vertical(true, -LEGACY_SPACING).unwrap();
        assert_eq!(clamped.spacing(), 0);

        for legacy in [&hbox, &vbox] {
            let id = legacy.add(shown_label("Child")).unwrap();
            assert!(
                legacy.query_child_packing(id).unwrap().expand,
                "HBox and VBox add expanding children"
            );
            OffscreenHost::cycle(&OwnedWidget::new(legacy.clone()));
            assert!(legacy.widget().is_destroyed());
            let _ = legacy.orientation();
        }
    });
}

#[test]
fn bin_get_child_through_concrete_bins() {
    on_scenario_stack(|| {
        let alignment = Alignment::new(0.5, 0.5, 1.0, 1.0).unwrap();
        assert!(alignment.get_child().is_none());
        let child = shown_label("Aligned");
        alignment.set_child(Some(child.clone())).unwrap();
        assert!(alignment.get_child().unwrap().shares_object_with(&child));

        let event_box = EventBox::new();
        assert!(event_box.get_child().is_none());
        let child = shown_label("Boxed");
        event_box.add(&child).unwrap();
        assert!(event_box.get_child().unwrap().shares_object_with(&child));

        let frame = Frame::new(Some("Title")).unwrap();
        assert!(
            frame.get_child().is_none(),
            "the label is not the bin child"
        );
        let child = shown_label("Framed");
        frame
            .set_child(FrameSlot::Content, Some(child.clone()))
            .unwrap();
        assert!(frame.get_child().unwrap().shares_object_with(&child));

        let viewport = Viewport::new(None, None);
        assert!(viewport.get_child().is_none());
        let child = shown_label("Viewed");
        viewport.set_child(Some(child.clone())).unwrap();
        assert!(viewport.get_child().unwrap().shares_object_with(&child));

        let owned = OwnedWidget::new(frame.clone());
        OffscreenHost::cycle(&owned);
        assert!(frame.get_child().is_none(), "destroy releases the child");
    });
}

#[test]
fn border_and_requisition_values_copy_and_free() {
    let border = Border::new();
    assert_eq!(border, Border::default());
    assert_eq!(
        (border.left, border.right, border.top, border.bottom),
        (0, 0, 0, 0)
    );
    let (left, right, top, bottom) = BORDER_SIDES;
    let custom = Border {
        left,
        right,
        top,
        bottom,
    };
    let copy = custom;
    assert_eq!(copy, custom, "copy keeps all four raw widths");
    assert_eq!(copy.right, right, "negative widths are kept");

    let requisition = Requisition::new();
    assert_eq!(requisition, Requisition::default());
    assert_eq!((requisition.width, requisition.height), (0, 0));
    let (width, height) = REQUISITION_SIZE;
    let custom = Requisition { width, height };
    let copy = custom;
    assert_eq!((copy.width, copy.height), REQUISITION_SIZE);
}
