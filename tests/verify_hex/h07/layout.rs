//! Module: hex_toolkit.tests.verify_hex.h07.layout
//! Purpose: Verify base-widget layout policy (alignment, margins, size requests, expansion and
//! GTK's request and allocation adjustments) and the logical WidgetTree registry.
//! Created: 2026-11-18
//! Architecture: Leaf widgets from the support module carry the properties; adjustments are
//! computed from committed WidgetLayoutProperties with exact signed results. WidgetTree tests
//! record committed structural events and check effective visibility and sensitivity.

use crate::hex_h07_support::{Log, leaf, owned, size};
use hex_toolkit::widget_layout::{
    WidgetAlignment, WidgetAxisAllocation, WidgetBaselines, WidgetLayoutAxis,
    WidgetLayoutDirection, WidgetLayoutError, WidgetMargins, WidgetSizeRequest,
};
use hex_toolkit::widget_tree::{WidgetTree, WidgetTreeChange, WidgetTreeError};

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;
const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
const RTL: WidgetLayoutDirection = WidgetLayoutDirection::RightToLeft;

#[test]
fn base_layout_policy_stores_alignment_margins_requests_and_expansion() {
    let widget = leaf("policy", 10, 10);
    assert_eq!(
        widget.set_alignment(H, WidgetAlignment::Baseline),
        Err(WidgetLayoutError::InvalidAlignment),
        "horizontal baseline is refused"
    );
    widget.set_alignment(V, WidgetAlignment::Baseline).unwrap();
    widget.set_alignment(H, WidgetAlignment::End).unwrap();
    let properties = widget.layout_properties();
    assert_eq!(
        properties.vertical_alignment(),
        WidgetAlignment::Fill,
        "legacy read"
    );
    assert_eq!(
        properties.vertical_alignment_with_baseline(),
        WidgetAlignment::Baseline
    );
    assert_eq!(properties.stored_alignment(H), WidgetAlignment::End);
    let margins = WidgetMargins {
        left: -3,
        right: 7,
        top: 2,
        bottom: i16::MAX,
    };
    widget.set_margins(margins).unwrap();
    assert_eq!(widget.layout_properties().margins(), margins);
    assert_eq!((margins.start(LTR), margins.end(LTR)), (-3, 7));
    assert_eq!((margins.start(RTL), margins.end(RTL)), (7, -3));
    let mirrored = margins.with_start(RTL, 11).with_end(RTL, 12);
    assert_eq!((mirrored.left, mirrored.right, mirrored.top), (12, 11, 2));
    assert_eq!(
        WidgetSizeRequest::new(0, -1).unwrap().width(),
        Some(1),
        "explicit zero normalizes to one"
    );
    assert_eq!(WidgetSizeRequest::new(0, -1).unwrap().height(), None);
    assert_eq!(
        WidgetSizeRequest::new(i32::MAX, 5).unwrap().as_signed(),
        (i32::MAX, 5)
    );
    widget.set_size_request(40, 0).unwrap();
    assert_eq!(
        widget.set_size_request(-2, 5),
        Err(WidgetLayoutError::InvalidSizeRequest)
    );
    assert_eq!(
        widget.layout_properties().size_request().as_signed(),
        (40, 1),
        "a refused request leaves the previous one"
    );
    let expansion = widget.layout_properties().expansion(H);
    assert!(!expansion.requested && !expansion.explicitly_set);
    assert!(
        expansion.resolve(true),
        "unset expansion follows the subtree"
    );
    widget.set_expand(H, false).unwrap();
    let expansion = widget.layout_properties().expansion(H);
    assert!(expansion.explicitly_set && !expansion.resolve(true));
    widget.set_expand(V, true).unwrap();
    widget.set_expand_override(V, false).unwrap();
    let vertical = widget.layout_properties().expansion(V);
    assert!(
        vertical.requested && !vertical.explicitly_set,
        "the flag survives"
    );
    assert!(!vertical.resolve(false));
    widget.destroy();
    assert!(widget.set_margins(WidgetMargins::default()).is_err());
}

#[test]
fn request_and_allocation_adjustments_follow_gtk_signed_arithmetic() {
    let widget = leaf("adjust", 10, 10);
    widget
        .set_margins(WidgetMargins {
            left: 4,
            right: -1,
            top: 3,
            bottom: 2,
        })
        .unwrap();
    widget.set_size_request(30, -1).unwrap();
    let properties = widget.layout_properties();
    assert_eq!(
        properties.adjust_size_request(H, size(10, 20)).unwrap(),
        size(33, 33),
        "explicit minimum raises natural too, then signed margins add"
    );
    assert_eq!(
        properties.adjust_size_request(V, size(5, 8)).unwrap(),
        size(10, 13)
    );
    let overflow = leaf("overflow", 1, 1);
    overflow
        .set_margins(WidgetMargins {
            left: 10,
            ..WidgetMargins::default()
        })
        .unwrap();
    assert_eq!(
        overflow
            .layout_properties()
            .adjust_size_request(H, size(i32::MAX - 5, i32::MAX - 5)),
        Err(WidgetLayoutError::ArithmeticOverflow)
    );
    widget.set_alignment(H, WidgetAlignment::Start).unwrap();
    let request = size(33, 43);
    let allocation = |direction| {
        widget
            .layout_properties()
            .adjust_size_allocation(
                H,
                direction,
                WidgetAxisAllocation {
                    request,
                    position: 100,
                    size: 80,
                },
            )
            .unwrap()
    };
    let start = allocation(LTR);
    assert_eq!(
        (start.position, start.size, start.request),
        (104, 40, size(30, 40)),
        "margins removed, Start keeps the natural width at the leading edge"
    );
    let mirrored = allocation(RTL);
    assert_eq!(
        (mirrored.position, mirrored.size),
        (141, 40),
        "Start becomes End in RTL"
    );
    widget.set_alignment(H, WidgetAlignment::Center).unwrap();
    let centered = allocation(LTR);
    assert_eq!((centered.position, centered.size), (122, 40));
    let undersized = widget
        .layout_properties()
        .adjust_size_allocation(
            H,
            LTR,
            WidgetAxisAllocation {
                request,
                position: 0,
                size: 2,
            },
        )
        .unwrap();
    assert_eq!(
        (undersized.position, undersized.size),
        (4, -1),
        "raw undersized geometry stays negative; the outer floor is the caller's"
    );
    let baselines = WidgetBaselines {
        minimum: 7,
        natural: -1,
    };
    let lifted = leaf("baseline", 1, 1);
    lifted
        .set_margins(WidgetMargins {
            top: 3,
            ..WidgetMargins::default()
        })
        .unwrap();
    let properties = lifted.layout_properties();
    assert_eq!(
        properties.adjust_baseline_request(baselines).unwrap(),
        WidgetBaselines {
            minimum: 10,
            natural: 2
        },
        "the top margin adds to both raw values, sentinel included"
    );
    assert_eq!(properties.adjust_baseline_allocation(8).unwrap(), 5);
    assert_eq!(properties.adjust_baseline_allocation(-1).unwrap(), -1);
    assert_eq!(properties.adjust_baseline_allocation(1).unwrap(), -2);
    lifted.set_size_request(-1, 20).unwrap();
    assert_eq!(
        lifted
            .layout_properties()
            .adjust_baseline_request(baselines)
            .unwrap(),
        WidgetBaselines {
            minimum: -1,
            natural: -1
        },
        "an explicit height suppresses baselines"
    );
}

fn describe(change: &WidgetTreeChange) -> String {
    match change {
        WidgetTreeChange::Inserted { node, position, .. } => {
            format!("inserted {} at {position}", node.widget.get_name())
        }
        WidgetTreeChange::Reparented {
            node,
            previous_position,
            position,
            ..
        } => format!(
            "reparented {} {previous_position}->{position}",
            node.widget.get_name()
        ),
        WidgetTreeChange::Removed { nodes, .. } => {
            let names: Vec<_> = nodes
                .iter()
                .map(|node| node.widget.get_name().to_string())
                .collect();
            format!("removed {names:?}")
        }
    }
}

#[test]
fn widget_trees_admit_reparent_atomically_and_reject_cycles() {
    let tree = WidgetTree::new();
    let log = Log::default();
    let sink = log.clone();
    tree.connect_changed(move |change| sink.push(describe(change)));
    let root = tree.insert(leaf("root", 1, 1), None, 0).unwrap();
    let a = tree.insert(leaf("a", 1, 1), Some(root), 0).unwrap();
    let b = tree.insert(leaf("b", 1, 1), Some(root), 1).unwrap();
    let shared = leaf("shared", 1, 1);
    let first = tree.insert(shared.clone(), Some(a), 0).unwrap();
    let second = tree.insert_object(owned(&shared), Some(b), 0).unwrap();
    assert_ne!(first, second, "one widget state may be admitted twice");
    let revision = tree.revision();
    assert_eq!(
        tree.insert(leaf("far", 1, 1), Some(root), 5),
        Err(WidgetTreeError::InvalidPosition)
    );
    let destroyed = leaf("destroyed", 1, 1);
    destroyed.destroy();
    assert_eq!(
        tree.insert(destroyed, None, 0),
        Err(WidgetTreeError::Destroyed)
    );
    assert_eq!(
        tree.reparent(root, Some(first), 0),
        Err(WidgetTreeError::Cycle)
    );
    assert_eq!(tree.reparent(a, Some(a), 0), Err(WidgetTreeError::Cycle));
    assert_eq!(
        tree.reparent(a, Some(root), 2),
        Err(WidgetTreeError::InvalidPosition)
    );
    tree.reparent(a, Some(root), 0).unwrap();
    assert_eq!(
        tree.revision(),
        revision,
        "rejections and no-ops commit nothing"
    );
    tree.reparent(a, Some(root), 1).unwrap();
    assert_eq!(tree.snapshot(root).unwrap().children, [b, a]);
    tree.reparent(first, None, 1).unwrap();
    assert_eq!(tree.roots(), [root, first]);
    assert_eq!(tree.snapshot(first).unwrap().parent, None);
    let other = WidgetTree::new();
    let foreign = other.insert(leaf("x", 1, 1), None, 0).unwrap();
    assert_eq!(tree.snapshot(foreign).err().map(|_| ()), Some(()));
    assert_eq!(
        tree.reparent(foreign, None, 0),
        Err(WidgetTreeError::ForeignNode)
    );
    assert_eq!(
        log.take(),
        [
            "inserted root at 0",
            "inserted a at 0",
            "inserted b at 1",
            "inserted shared at 0",
            "inserted shared at 0",
            "reparented a 0->1",
            "reparented shared 0->1"
        ]
    );
}

#[test]
fn removing_a_subtree_keeps_widget_state_and_effective_policy_needs_every_ancestor() {
    let tree = WidgetTree::new();
    let (root_widget, child_widget, leaf_widget) =
        (leaf("root", 1, 1), leaf("child", 1, 1), leaf("leaf", 1, 1));
    let root = tree.insert(root_widget.clone(), None, 0).unwrap();
    let child = tree.insert(child_widget.clone(), Some(root), 0).unwrap();
    let grandchild = tree.insert(leaf_widget.clone(), Some(child), 0).unwrap();
    assert!(tree.is_effectively_visible(grandchild).unwrap());
    root_widget.set_sensitive(false).unwrap();
    assert!(!tree.is_effectively_sensitive(grandchild).unwrap());
    assert!(
        tree.is_effectively_visible(grandchild).unwrap(),
        "sensitivity and visibility are separate"
    );
    root_widget.set_sensitive(true).unwrap();
    child_widget.hide().unwrap();
    assert!(!tree.is_effectively_visible(grandchild).unwrap());
    child_widget.show().unwrap();
    child_widget.set_child_visible(false).unwrap();
    assert!(!tree.is_effectively_visible(grandchild).unwrap());
    child_widget.set_child_visible(true).unwrap();
    let log = Log::default();
    let (sink, weak) = (log.clone(), tree.downgrade());
    tree.connect_changed(move |change| {
        sink.push(describe(change));
        let tree = weak.upgrade().unwrap();
        sink.push(format!("live {}", tree.len()));
    });
    tree.remove_subtree(child).unwrap();
    assert_eq!(log.take(), ["removed [\"child\", \"leaf\"]", "live 1"]);
    assert!(!child_widget.is_destroyed() && !leaf_widget.is_destroyed());
    assert_eq!(
        tree.snapshot(grandchild).err(),
        Some(WidgetTreeError::MissingNode)
    );
    assert_eq!(
        tree.remove_subtree(child),
        Err(WidgetTreeError::MissingNode)
    );
    let dead = tree.insert(leaf("dead", 1, 1), Some(root), 0).unwrap();
    tree.snapshot(dead).unwrap().widget.destroy();
    assert!(
        !tree.is_effectively_visible(dead).unwrap(),
        "destroyed nodes are ineffective"
    );
    assert!(tree.snapshot(dead).is_ok(), "destroyed nodes stay readable");
    assert_eq!(
        tree.insert(leaf("under dead", 1, 1), Some(dead), 0),
        Err(WidgetTreeError::Destroyed)
    );
    assert_eq!(
        tree.reparent(dead, None, 0),
        Err(WidgetTreeError::Destroyed)
    );
    tree.remove_subtree(dead).unwrap();
    let weak = tree.downgrade();
    drop(tree);
    assert!(weak.upgrade().is_none(), "observers hold the tree weakly");
    assert!(
        !root_widget.is_destroyed(),
        "dropping the registry keeps widget state"
    );
}
