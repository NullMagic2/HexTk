//! Module: hex_toolkit.tests.verify_hex.b4.groups
//! Purpose: Verify that can-default (not receives-default) requeues size-group peers on Xvfb,
//! and the life states of size-group peer closures and grouped measurement.
//! Created: 2026-11-29
//! Architecture: Support leaves record every size_allocate; an unchanged allocation is only
//! repeated for a widget whose own request was queued, so a peer's extra allocation proves the
//! group invalidation and an ungrouped sibling is the control.

use crate::hex_h07_support::{
    QUIET_PERIOD, Scene, leaf, leaf_sized, on_scenario_stack, owned, size,
};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::size_group::{
    SizeGroupError, SizeGroupMeasureQuery, SizeGroupMode, SizeGroupRegistry, SizeGroupRequest,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;

#[test]
fn can_default_changes_requeue_size_group_peers_while_receives_default_does_not() {
    on_scenario_stack(|| {
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.widget().show().unwrap();
        let (origin, _) = leaf_sized("origin", size(20, 20), size(10, 10));
        let (peer, peer_spec) = leaf_sized("peer", size(30, 30), size(10, 10));
        let (control, control_spec) = leaf_sized("control", size(25, 25), size(10, 10));
        for (widget, row_name) in [(&origin, "r1"), (&peer, "r2"), (&control, "r3")] {
            let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
            row.widget().set_name(Some(row_name)).unwrap();
            row.widget().show().unwrap();
            row.add(owned(widget)).unwrap();
            column.add(OwnedWidget::new(row.clone())).unwrap();
        }
        let registry = SizeGroupRegistry::new();
        let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let origin_id = group.add_widget(&origin).unwrap();
        group.add_widget(&peer).unwrap();
        let scene = Scene::open(&OwnedWidget::new(column.clone()), 120, 60);
        scene.settle_for(QUIET_PERIOD);
        let counts = || {
            (
                peer_spec.allocations.borrow().len(),
                control_spec.allocations.borrow().len(),
            )
        };
        let settle = |expect_peer: usize| {
            let quiet = scene.settle_until(|| counts().0 >= expect_peer);
            scene.settle_for(QUIET_PERIOD);
            quiet
        };
        let start = counts();
        origin.set_can_default(true).unwrap();
        assert!(settle(start.0 + 1), "the peer is allocated again");
        let after_permission = counts();
        assert_eq!(
            after_permission,
            (start.0 + 1, start.1),
            "only the grouped peer repeats its unchanged allocation; the ungrouped sibling not"
        );
        origin.set_can_default(true).unwrap();
        origin.set_receives_default(true).unwrap();
        origin.set_receives_default(false).unwrap();
        settle(0);
        assert_eq!(
            counts(),
            after_permission,
            "same-value can-default and receives-default changes queue no request"
        );
        assert!(origin.can_default() && !origin.receives_default());
        group.remove_widget(origin_id).unwrap();
        settle(0);
        let after_removal = counts();
        origin.set_can_default(false).unwrap();
        settle(0);
        assert_eq!(
            counts(),
            after_removal,
            "after leaving the group the origin's resize reaches no former peer"
        );
        origin.destroy();
        assert!(
            origin.set_can_default(true).is_err(),
            "a destroyed widget refuses the selector"
        );
        assert!(!origin.can_default(), "the refused write is not committed");
        drop(scene);
    });
}

fn request(minimum: u32, natural: u32) -> SizeGroupRequest {
    SizeGroupRequest {
        size: RequestedSize::new(minimum, natural).unwrap(),
        baselines: None,
    }
}

fn widths(query: &SizeGroupMeasureQuery) -> Result<SizeGroupRequest, SizeGroupError> {
    let widget = query
        .peer
        .widget
        .upgrade()
        .expect("measured peers are live");
    let width = widget.get_name().len() as u32 * 10;
    Ok(request(width, width + 1))
}

#[test]
fn peer_closures_and_measurements_follow_member_destruction_group_removal_and_registry_drop() {
    let registry = SizeGroupRegistry::new();
    let horizontal = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    let both = registry.create_group(SizeGroupMode::Both).unwrap();
    let (a, bb, ccc) = (leaf("a", 1, 1), leaf("bb", 1, 1), leaf("ccc", 1, 1));
    let id_a = horizontal.add_widget(&a).unwrap();
    let id_b = horizontal.add_widget(&bb).unwrap();
    both.add_widget(&bb).unwrap();
    let id_c = both.add_widget(&ccc).unwrap();
    let measured = registry.measure(id_a, H, Some(9), &mut widths).unwrap();
    assert_eq!(
        (
            measured.size.minimum(),
            measured.size.natural(),
            measured.peers.len()
        ),
        (30, 31, 3),
        "a reaches ccc through bb's Both group"
    );
    let captured = registry.peers(id_a, H).unwrap();
    ccc.destroy();
    assert!(
        captured.peers.iter().any(|peer| peer.id == id_c),
        "an earlier closure is an owned value"
    );
    let measured = registry.measure(id_a, H, None, &mut widths).unwrap();
    assert_eq!(
        (measured.size.minimum(), measured.peers.clone()),
        (20, vec![id_a, id_b]),
        "a destroyed member leaves later closures and maxima"
    );
    assert_eq!(
        registry.peers(id_c, H).err(),
        Some(SizeGroupError::UnknownWidget)
    );
    horizontal.set_ignore_hidden(true).unwrap();
    a.hide().unwrap();
    let hidden = registry.measure(id_a, H, None, &mut widths).unwrap();
    assert_eq!(
        (hidden.size.minimum(), hidden.peers.len()),
        (0, 0),
        "a hidden origin short-circuits before traversal"
    );
    assert_eq!(
        registry.peers(id_a, H).unwrap().peers.len(),
        1,
        "an ignore-hidden group is not entered from a hidden origin"
    );
    a.show().unwrap();
    assert_eq!(
        registry.peers(id_a, H).unwrap().peers.len(),
        2,
        "showing the origin again re-enters the group"
    );
    let removed_group = {
        let id = std::rc::Rc::new(std::cell::Cell::new(None));
        let slot = id.clone();
        horizontal
            .connect_property_notified(move |note| slot.set(Some(note.group)))
            .unwrap();
        horizontal.set_mode(SizeGroupMode::Both).unwrap();
        id.get().unwrap()
    };
    registry.remove_group(removed_group).unwrap();
    let alone = registry.measure(id_a, V, None, &mut widths).unwrap();
    assert_eq!(
        (alone.peers.clone(), alone.size.minimum()),
        (vec![id_a], 10),
        "after its only group is removed the origin measures alone"
    );
    let weak_peers: Vec<_> = registry
        .peers(id_b, V)
        .unwrap()
        .peers
        .iter()
        .map(|peer| peer.widget.clone())
        .collect();
    drop((horizontal, both, registry));
    bb.destroy();
    drop(bb);
    assert!(
        weak_peers.iter().all(|widget| widget.upgrade().is_none()),
        "captured peers hold their widgets weakly"
    );
    a.destroy();
}
