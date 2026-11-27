//! Module: hex_toolkit.tests.verify_deep.d03.boxes
//! Purpose: Verify GtkBox allocation arithmetic against gtk_box_size_allocate_no_center and
//! _with_center: homogeneous remainders, expand remainders, fill and padding, pack_end, RTL,
//! the center widget, baseline positions, reorder_child and child-notify, spacing notify.
//! Created: 2026-11-17
//! Architecture: Boxes of d03 Leaf children are allocated directly, so every rectangle is the
//! box's own arithmetic followed by the child's adjust_size_allocation (FILL by default).

use crate::deep_d03_harness::{
    allocation_of, entries, leaf, notify_log, owned, rect, vertical, width_of,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_box::{
    WidgetBox, WidgetBoxBaselinePosition, WidgetBoxPack, WidgetBoxPacking,
};
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutDirection};

fn row(spacing: i16) -> WidgetBox {
    let row = WidgetBox::new(BoxOrientation::Horizontal, spacing);
    row.widget().show().unwrap();
    row
}

fn child_notify_log(widget: &WidgetState, log: &NameLog) {
    let (sink, name) = (log.clone(), widget.get_name().to_string());
    widget
        .connect_child_notify(move |event| sink.push(&format!("{name}:{}", event.property)))
        .unwrap();
}

#[test]
fn homogeneous_box_spreads_the_remainder_over_the_first_children() {
    on_scenario_stack(|| {
        let row = row(4);
        row.set_homogeneous(true).unwrap();
        let children: Vec<_> = [10, 20, 30]
            .iter()
            .map(|width| leaf("child", *width, 10).0)
            .collect();
        for child in &children {
            row.add(owned(child)).unwrap();
        }
        assert_eq!(width_of(&row.widget()), (98, 98), "3 x widest + 2 spacings");
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        let placed: Vec<_> = children.iter().map(allocation_of).collect();
        assert_eq!(placed, ["0,0 31x10", "35,0 31x10", "70,0 30x10"]);
        row.widget().destroy();
    });
}

#[test]
fn expanding_children_share_the_extra_space_and_its_remainder() {
    on_scenario_stack(|| {
        let row = row(0);
        let (a, _) = leaf("a", 10, 10);
        let (b, _) = leaf("b", 10, 10);
        let (c, _) = leaf("c", 10, 10);
        row.pack_start(owned(&a), true, true, 0).unwrap();
        row.pack_start(owned(&b), false, true, 0).unwrap();
        row.pack_start(owned(&c), true, true, 0).unwrap();
        row.widget().size_allocate(rect(0, 0, 101, 10)).unwrap();
        assert_eq!(
            [&a, &b, &c].map(allocation_of),
            ["0,0 46x10", "46,0 10x10", "56,0 45x10"]
        );
        row.widget().destroy();
    });
}

#[test]
fn a_non_fill_child_is_centred_at_its_size_inside_its_padded_slot() {
    on_scenario_stack(|| {
        let row = row(0);
        let (child, _) = leaf("child", 20, 10);
        row.pack_start(owned(&child), true, false, 5).unwrap();
        assert_eq!(width_of(&row.widget()), (30, 30), "padding on both sides");
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!(allocation_of(&child), "40,0 20x10");
        let id = row.snapshot().children[0].id;
        row.set_child_packing(
            id,
            WidgetBoxPacking {
                expand: true,
                fill: true,
                padding: 5,
                pack: WidgetBoxPack::Start,
            },
        )
        .unwrap();
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!(
            allocation_of(&child),
            "5,0 90x10",
            "fill takes the slot minus padding"
        );
        row.widget().destroy();
    });
}

#[test]
fn pack_end_children_stack_from_the_end_in_packing_order() {
    on_scenario_stack(|| {
        let row = row(5);
        let (a, _) = leaf("a", 10, 10);
        let (b, _) = leaf("b", 20, 10);
        let (c, _) = leaf("c", 30, 10);
        row.pack_start(owned(&a), false, true, 0).unwrap();
        row.pack_end(owned(&b), false, true, 0).unwrap();
        row.pack_end(owned(&c), false, true, 0).unwrap();
        assert_eq!(width_of(&row.widget()), (70, 70));
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!(
            [&a, &b, &c].map(allocation_of),
            ["0,0 10x10", "80,0 20x10", "45,0 30x10"]
        );
        row.widget().destroy();
    });
}

#[test]
fn rtl_mirrors_the_children_of_a_horizontal_box() {
    on_scenario_stack(|| {
        let row = row(0);
        let (a, _) = leaf("a", 10, 10);
        let (b, _) = leaf("b", 20, 10);
        row.add(owned(&a)).unwrap();
        row.add(owned(&b)).unwrap();
        row.widget()
            .set_direction(Some(WidgetLayoutDirection::RightToLeft))
            .unwrap();
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!([&a, &b].map(allocation_of), ["90,0 10x10", "70,0 20x10"]);
        row.widget()
            .set_direction(Some(WidgetLayoutDirection::LeftToRight))
            .unwrap();
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!([&a, &b].map(allocation_of), ["0,0 10x10", "10,0 20x10"]);
        row.widget().destroy();
    });
}

#[test]
fn the_center_widget_is_centred_unless_a_side_pushes_it() {
    on_scenario_stack(|| {
        let row = row(0);
        let (start, start_spec) = leaf("start", 10, 10);
        let (end, _) = leaf("end", 20, 10);
        let (center, _) = leaf("center", 30, 10);
        row.pack_start(owned(&start), false, true, 0).unwrap();
        row.pack_end(owned(&end), false, true, 0).unwrap();
        row.set_center_widget(Some(&owned(&center))).unwrap();
        assert!(row.center_widget().is_some());
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!(
            [&start, &center, &end].map(allocation_of),
            ["0,0 10x10", "35,0 30x10", "80,0 20x10"]
        );
        start_spec.set_size(50, 10);
        start.queue_resize().unwrap();
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!(
            allocation_of(&center),
            "50,0 30x10",
            "the centre slides right of the start side"
        );
        row.set_center_widget(None).unwrap();
        assert!(row.center_widget().is_none());
        assert_eq!(center.container_parent().map(|_| ()), None);
        row.widget().destroy();
    });
}

#[test]
fn baseline_position_places_the_shared_baseline_in_a_taller_box() {
    on_scenario_stack(|| {
        let row = row(0);
        let (a, a_spec) = leaf("a", 10, 20);
        let (b, b_spec) = leaf("b", 10, 30);
        a_spec.baseline.set(Some(15));
        b_spec.baseline.set(Some(10));
        for child in [&a, &b] {
            child
                .set_alignment(vertical(), WidgetAlignment::Baseline)
                .unwrap();
            row.add(owned(child)).unwrap();
        }
        // gtksizerequest.c ignores the baseline of a widget whose valign is not BASELINE.
        let (_, ignored) = row
            .widget()
            .get_preferred_height_and_baseline_for_width(-1)
            .unwrap();
        assert_eq!(ignored.minimum, -1);
        row.widget()
            .set_alignment(vertical(), WidgetAlignment::Baseline)
            .unwrap();
        let (height, baselines) = row
            .widget()
            .get_preferred_height_and_baseline_for_width(-1)
            .unwrap();
        assert_eq!(height.minimum, 35, "15 above plus 20 below the baseline");
        assert_eq!(baselines.minimum, 15);
        let log = NameLog::default();
        notify_log(&row.widget(), &["baseline-position"], &log);
        let expected = [
            (WidgetBoxBaselinePosition::Center, 27),
            (WidgetBoxBaselinePosition::Top, 15),
            (WidgetBoxBaselinePosition::Bottom, 40),
        ];
        for (position, baseline) in expected {
            row.set_baseline_position(position).unwrap();
            row.widget().size_allocate(rect(0, 0, 20, 60)).unwrap();
            assert_eq!(
                [a.allocated_baseline(), b.allocated_baseline()],
                [baseline, baseline],
                "{position:?}"
            );
        }
        assert_eq!(log.len(), 2, "the default CENTER write notifies nothing");
        row.widget().destroy();
    });
}

#[test]
fn reorder_child_moves_the_allocation_and_notifies_position_of_the_moved_child() {
    on_scenario_stack(|| {
        let row = row(0);
        let (a, _) = leaf("a", 10, 10);
        let (b, _) = leaf("b", 20, 10);
        let (c, _) = leaf("c", 30, 10);
        for child in [&a, &b, &c] {
            row.add(owned(child)).unwrap();
        }
        let log = NameLog::default();
        for child in [&a, &b, &c] {
            child_notify_log(child, &log);
        }
        let c_id = row.snapshot().children[2].id;
        row.reorder_child(c_id, 0).unwrap();
        assert_eq!(log.names(), ["c:position"]);
        row.widget().size_allocate(rect(0, 0, 60, 10)).unwrap();
        assert_eq!(
            [&c, &a, &b].map(allocation_of),
            ["0,0 30x10", "30,0 10x10", "40,0 20x10"]
        );
        log.clear();
        row.reorder_child(c_id, 0).unwrap();
        assert_eq!(log.len(), 0, "the current index is a no-op");
        row.reorder_child(c_id, -1).unwrap();
        assert_eq!(log.names(), ["c:position"], "-1 moves to the end");
        assert_eq!(row.snapshot().children[2].id, c_id);
        row.widget().destroy();
    });
}

#[test]
fn set_child_packing_notifies_only_changed_child_properties_in_one_batch() {
    on_scenario_stack(|| {
        let row = row(0);
        let (a, _) = leaf("a", 10, 10);
        row.add(owned(&a)).unwrap();
        let log = NameLog::default();
        child_notify_log(&a, &log);
        let id = row.snapshot().children[0].id;
        let mut packing = row.query_child_packing(id).unwrap();
        assert_eq!(
            (packing.expand, packing.fill, packing.padding, packing.pack),
            (false, true, 0, WidgetBoxPack::Start),
            "gtk_container_add packing defaults"
        );
        packing.expand = true;
        packing.padding = 3;
        row.set_child_packing(id, packing).unwrap();
        let mut names = log.names();
        names.sort();
        assert_eq!(names, ["a:expand", "a:padding"]);
        log.clear();
        row.set_child_packing(id, packing).unwrap();
        assert_eq!(log.len(), 0, "an equal packing notifies nothing");
        row.widget().destroy();
    });
}

#[test]
fn spacing_and_homogeneous_notify_once_and_resize_the_request() {
    on_scenario_stack(|| {
        let row = row(0);
        for width in [10, 20, 30] {
            row.add(owned(&leaf("child", width, 10).0)).unwrap();
        }
        let log = NameLog::default();
        notify_log(&row.widget(), &["spacing", "homogeneous"], &log);
        row.set_spacing(6).unwrap();
        row.set_spacing(6).unwrap();
        assert_eq!(width_of(&row.widget()), (72, 72));
        row.set_homogeneous(true).unwrap();
        assert_eq!(width_of(&row.widget()), (102, 102));
        assert_eq!(log.names(), entries(&["spacing", "homogeneous"]));
        let column = WidgetBox::new(BoxOrientation::Vertical, 2);
        column.widget().show().unwrap();
        column.add(owned(&leaf("tall", 5, 10).0)).unwrap();
        column.add(owned(&leaf("short", 8, 4).0)).unwrap();
        assert_eq!(width_of(&column.widget()), (8, 8));
        let height = column.widget().get_preferred_height().unwrap();
        assert_eq!(height.minimum, 16);
        row.widget().destroy();
        column.widget().destroy();
    });
}
