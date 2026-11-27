//! Module: hex_toolkit.tests.verify_deep.d03.groups
//! Purpose: Verify GtkSizeGroup: the mode decides which axis peers share, mode changes and
//! membership changes take effect at once, hidden members, ignore-hidden traversal and
//! property notification, and grouped widgets in different boxes allocate alike.
//! Created: 2026-11-17
//! Architecture: Groups come from one SizeGroupRegistry; members are d03 Leaf widgets.
//! gtksizerequest.c measures every widget of the closure built by gtksizegroup.c
//! add_widget_to_closure, where ignore-hidden only stops traversal through hidden widgets.

use crate::deep_d03_harness::{allocation_of, height_of, leaf, owned, rect, width_of};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::size_group::{SizeGroupMode, SizeGroupRegistry};
use hex_toolkit::widget_box::WidgetBox;

#[test]
fn the_mode_decides_which_axis_the_members_share() {
    on_scenario_stack(|| {
        let registry = SizeGroupRegistry::new();
        let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let (a, _) = leaf("a", 30, 10);
        let (b, _) = leaf("b", 70, 40);
        group.add_widget(&a).unwrap();
        group.add_widget(&b).unwrap();
        assert_eq!((width_of(&a), height_of(&a)), ((70, 70), (10, 10)));
        group.set_mode(SizeGroupMode::Vertical).unwrap();
        assert_eq!(
            (width_of(&a), height_of(&a)),
            ((30, 30), (40, 40)),
            "a mode change invalidates the cached requests"
        );
        group.set_mode(SizeGroupMode::Both).unwrap();
        assert_eq!((width_of(&a), height_of(&a)), ((70, 70), (40, 40)));
        group.set_mode(SizeGroupMode::None).unwrap();
        assert_eq!((width_of(&a), height_of(&a)), ((30, 30), (10, 10)));
        a.destroy();
        b.destroy();
    });
}

#[test]
fn removing_a_member_restores_its_own_request_and_the_peers_requests() {
    on_scenario_stack(|| {
        let registry = SizeGroupRegistry::new();
        let group = registry.create_group(SizeGroupMode::Both).unwrap();
        let (a, _) = leaf("a", 30, 10);
        let (b, _) = leaf("b", 70, 40);
        group.add_widget(&a).unwrap();
        let b_id = group.add_widget(&b).unwrap();
        assert_eq!(width_of(&a), (70, 70));
        assert_eq!(group.get_widgets().unwrap().len(), 2);
        group.remove_widget(b_id).unwrap();
        assert_eq!(width_of(&a), (30, 30), "removal resizes the former peers");
        assert_eq!(width_of(&b), (70, 70));
        assert_eq!(group.get_widgets().unwrap().len(), 1);
        assert!(
            group.remove_widget(b_id).is_err(),
            "a removed member is unknown"
        );
        a.destroy();
        b.destroy();
    });
}

#[test]
fn a_hidden_member_requests_zero_but_its_size_still_reaches_visible_peers() {
    on_scenario_stack(|| {
        let registry = SizeGroupRegistry::new();
        let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let (a, _) = leaf("a", 30, 10);
        let (b, _) = leaf("b", 70, 40);
        group.add_widget(&a).unwrap();
        group.add_widget(&b).unwrap();
        b.hide().unwrap();
        assert_eq!(width_of(&b), (0, 0), "a hidden widget requests nothing");
        assert_eq!(
            width_of(&a),
            (70, 70),
            "gtksizerequest.c queries every widget of the closure"
        );
        a.destroy();
        b.destroy();
    });
}

#[test]
fn ignore_hidden_stops_the_closure_from_crossing_a_hidden_member() {
    on_scenario_stack(|| {
        let registry = SizeGroupRegistry::new();
        let first = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let second = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let (a, _) = leaf("a", 30, 10);
        let (bridge, _) = leaf("bridge", 50, 10);
        let (far, _) = leaf("far", 100, 10);
        first.add_widget(&a).unwrap();
        first.add_widget(&bridge).unwrap();
        second.add_widget(&bridge).unwrap();
        second.add_widget(&far).unwrap();
        bridge.hide().unwrap();
        assert_eq!(
            width_of(&a),
            (100, 100),
            "the closure crosses the hidden bridge"
        );
        let log = NameLog::default();
        let sink = log.clone();
        second
            .connect_property_notified(move |event| sink.push(event.property.name()))
            .unwrap();
        second.set_ignore_hidden(true).unwrap();
        second.set_ignore_hidden(true).unwrap();
        assert_eq!(log.names(), ["ignore-hidden"], "notified once");
        assert!(second.ignore_hidden().unwrap());
        assert_eq!(
            width_of(&a),
            (50, 50),
            "the hidden bridge is measured but not crossed"
        );
        for widget in [a, bridge, far] {
            widget.destroy();
        }
    });
}

#[test]
fn grouped_children_of_different_boxes_allocate_the_same_width() {
    on_scenario_stack(|| {
        let registry = SizeGroupRegistry::new();
        let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.widget().show().unwrap();
        let mut labels = Vec::new();
        for width in [25, 60] {
            let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
            row.widget().show().unwrap();
            let (label, _) = leaf("label", width, 10);
            let (field, _) = leaf("field", 10, 10);
            row.add(owned(&label)).unwrap();
            row.add(owned(&field)).unwrap();
            group.add_widget(&label).unwrap();
            column
                .add(hex_toolkit::widget_object::OwnedWidget::new(row))
                .unwrap();
            labels.push((label, field));
        }
        column.widget().size_allocate(rect(0, 0, 200, 20)).unwrap();
        for (label, field) in &labels {
            assert_eq!(label.allocation().width, 60);
            assert_eq!(field.allocation().x, 60, "{}", allocation_of(field));
        }
        let log = NameLog::default();
        let sink = log.clone();
        group
            .connect_property_notified(move |event| sink.push(event.property.name()))
            .unwrap();
        group.set_mode(SizeGroupMode::Horizontal).unwrap();
        assert_eq!(log.len(), 0, "an equal mode notifies nothing");
        group.set_mode(SizeGroupMode::Vertical).unwrap();
        assert_eq!(log.names(), ["mode"]);
        column.widget().size_allocate(rect(0, 0, 200, 21)).unwrap();
        assert_eq!(labels[0].1.allocation().x, 25, "ungrouped widths again");
        column.widget().destroy();
    });
}
