//! Module: hex_toolkit.tests.verify_hex.h07.groups
//! Purpose: Verify size-group identities, membership order, mode and ignore-hidden policy, axis
//! peer traversal, grouped measurement, widget request integration and group lifetime.
//! Created: 2026-11-18
//! Architecture: A SizeGroupRegistry holds support Leaf widgets; explicit provider closures
//! return each peer's ungrouped request so maxima and dropped baselines are exact, and widget
//! preferred sizes show the registry applied to real requests.

use crate::hex_h07_support::{Log, leaf, owned, width_of};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::size_group::{
    SizeGroupChangeKind, SizeGroupError, SizeGroupMeasureQuery, SizeGroupMode, SizeGroupProperty,
    SizeGroupPropertyValue, SizeGroupRegistry, SizeGroupRequest,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetBaselines, WidgetLayoutAxis};
use std::cell::Cell;
use std::rc::Rc;

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;

fn names(widgets: &[WidgetState]) -> Vec<String> {
    widgets
        .iter()
        .map(|widget| widget.get_name().to_string())
        .collect()
}

#[test]
fn group_membership_is_newest_first_deduplicated_and_registry_scoped() {
    let registry = SizeGroupRegistry::new();
    let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    let (a, b) = (leaf("a", 10, 5), leaf("b", 30, 7));
    let log = Log::default();
    let sink = log.clone();
    group
        .connect_changed(move |kind| {
            sink.push(match kind {
                SizeGroupChangeKind::MemberAdded(_) => "added",
                SizeGroupChangeKind::MemberRemoved(_) => "removed",
                SizeGroupChangeKind::Mode => "mode",
                SizeGroupChangeKind::IgnoreHidden => "ignore-hidden",
                SizeGroupChangeKind::Removed => "group removed",
            })
        })
        .unwrap();
    let id_a = group.add_widget(&a).unwrap();
    let id_b = group.add_widget(&b).unwrap();
    assert_eq!(
        group.add_widget(&a).unwrap(),
        id_a,
        "one registration per widget"
    );
    assert_eq!(
        names(&group.get_widgets().unwrap()),
        ["b", "a"],
        "newest first"
    );
    assert_eq!(group.members().unwrap(), [id_b, id_a]);
    let second = registry.create_group(SizeGroupMode::Vertical).unwrap();
    assert_eq!(
        second.add_widget(&a).unwrap(),
        id_a,
        "groups of one registry share the widget identity"
    );
    let foreign = SizeGroupRegistry::new()
        .create_group(SizeGroupMode::Both)
        .unwrap();
    assert!(
        foreign.add_widget(&a).is_err(),
        "a widget belongs to one registry domain at a time"
    );
    assert_eq!(
        width_of(&a),
        (30, 30),
        "widget requests apply the group maximum"
    );
    assert_eq!(width_of(&b), (30, 30));
    assert_eq!(
        a.get_preferred_height().unwrap().minimum,
        5,
        "the Vertical group holds only a"
    );
    group.remove_widget(id_b).unwrap();
    assert_eq!(group.remove_widget(id_b), Err(SizeGroupError::NotMember));
    assert_eq!(width_of(&a), (10, 10), "removal drops the shared request");
    registry.widget(id_b).unwrap();
    b.destroy();
    assert_eq!(
        registry.widget(id_b).err(),
        Some(SizeGroupError::UnknownWidget),
        "destruction forgets the registration"
    );
    assert_eq!(
        group.add_widget(&b).err(),
        Some(SizeGroupError::DestroyedWidget)
    );
    assert_eq!(
        log.take(),
        ["added", "added", "removed"],
        "a duplicate add emits nothing"
    );
    let second_id = Rc::new(Cell::new(None));
    let slot = second_id.clone();
    second
        .connect_property_notified(move |note| slot.set(Some(note.group)))
        .unwrap();
    second.set_ignore_hidden(true).unwrap();
    registry.remove_group(second_id.get().unwrap()).unwrap();
    assert_eq!(second.mode(), Err(SizeGroupError::UnknownGroup));
    assert_eq!(
        second.add_widget(&a).err(),
        Some(SizeGroupError::UnknownGroup)
    );
    a.destroy();
}

#[test]
fn group_modes_and_ignore_hidden_select_axis_peers_transitively() {
    let registry = SizeGroupRegistry::new();
    let horizontal = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    let both = registry.create_group(SizeGroupMode::Both).unwrap();
    let (a, b, c) = (leaf("a", 1, 1), leaf("b", 1, 1), leaf("c", 1, 1));
    let id_a = horizontal.add_widget(&a).unwrap();
    let id_b = horizontal.add_widget(&b).unwrap();
    let id_c = both.add_widget(&c).unwrap();
    both.add_widget(&b).unwrap();
    let peer_ids = |origin, axis| -> Vec<_> {
        registry
            .peers(origin, axis)
            .unwrap()
            .peers
            .iter()
            .map(|peer| peer.id)
            .collect()
    };
    let mut horizontal_peers = peer_ids(id_a, H);
    horizontal_peers.sort();
    let mut expected = vec![id_a, id_b, id_c];
    expected.sort();
    assert_eq!(
        horizontal_peers, expected,
        "a reaches c through b's Both group"
    );
    let mut vertical_peers = peer_ids(id_c, V);
    vertical_peers.sort();
    let mut expected = vec![id_b, id_c];
    expected.sort();
    assert_eq!(
        vertical_peers, expected,
        "the Horizontal group is skipped vertically"
    );
    assert_eq!(
        peer_ids(id_a, V),
        [id_a],
        "the origin alone when no group covers the axis"
    );
    let notes = Log::default();
    let sink = notes.clone();
    both.connect_property_notified(move |note| {
        sink.push(format!(
            "{} {:?}->{:?}",
            note.property.name(),
            note.previous,
            note.current
        ))
    })
    .unwrap();
    both.set_mode(SizeGroupMode::Vertical).unwrap();
    both.set_mode(SizeGroupMode::Vertical).unwrap();
    both.set_ignore_hidden(true).unwrap();
    assert_eq!(
        both.set_property(
            SizeGroupProperty::Mode,
            SizeGroupPropertyValue::Boolean(true)
        ),
        Err(SizeGroupError::PropertyTypeMismatch(
            SizeGroupProperty::Mode
        ))
    );
    assert_eq!(
        notes.take(),
        [
            "mode Mode(Both)->Mode(Vertical)",
            "ignore-hidden Boolean(false)->Boolean(true)"
        ]
    );
    assert_eq!(
        peer_ids(id_a, H).len(),
        2,
        "the Vertical group no longer links widths"
    );
    c.hide().unwrap();
    let peers = registry.peers(id_c, V).unwrap();
    assert_eq!(
        peers.peers.len(),
        1,
        "an ignore-hidden group is not entered from a hidden origin"
    );
    assert!(!peers.peers[0].locally_visible);
    let reached = registry.peers(id_b, V).unwrap();
    assert!(
        reached
            .peers
            .iter()
            .any(|peer| peer.id == id_c && !peer.effectively_visible),
        "a hidden member reached from a visible origin stays in the closure"
    );
    for widget in [a, b, c] {
        widget.destroy();
    }
}

fn request(minimum: u32, natural: u32, baseline: Option<i32>) -> SizeGroupRequest {
    SizeGroupRequest {
        size: RequestedSize::new(minimum, natural).unwrap(),
        baselines: baseline.map(|value| WidgetBaselines {
            minimum: value,
            natural: value,
        }),
    }
}

#[test]
fn grouped_measurement_takes_peer_maxima_with_one_constraint_and_drops_baselines() {
    let registry = SizeGroupRegistry::new();
    let group = registry.create_group(SizeGroupMode::Both).unwrap();
    let (a, b) = (leaf("a", 1, 1), leaf("b", 1, 1));
    let id_a = group.add_widget(&a).unwrap();
    group.add_widget(&b).unwrap();
    let loner = leaf("loner", 1, 1);
    let id_loner = registry.register_widget(&loner).unwrap();
    let log = Log::default();
    let sink = log.clone();
    let mut provider = |query: &SizeGroupMeasureQuery| {
        let widget = query.peer.widget.upgrade().unwrap();
        let name = widget.get_name().to_string();
        sink.push(format!(
            "{name} {:?} {:?} baselines {}",
            query.axis, query.for_size, query.include_baselines
        ));
        Ok(match name.as_str() {
            "a" => request(10, 40, Some(3)),
            "b" => request(25, 30, Some(4)),
            _ => request(6, 9, Some(2)),
        })
    };
    let grouped = registry.measure(id_a, V, Some(77), &mut provider).unwrap();
    assert_eq!(
        (grouped.size.minimum(), grouped.size.natural()),
        (25, 40),
        "independent maxima of minimum and natural"
    );
    assert_eq!(grouped.baselines, None, "grouped requests drop baselines");
    let mut queries = log.take();
    queries.sort();
    assert_eq!(
        queries,
        [
            "a Vertical Some(77) baselines false",
            "b Vertical Some(77) baselines false"
        ],
        "every peer gets the same counterpart constraint"
    );
    let alone = registry.measure(id_loner, V, None, &mut provider).unwrap();
    assert_eq!(
        alone.baselines,
        Some(WidgetBaselines {
            minimum: 2,
            natural: 2
        }),
        "an ungrouped vertical origin keeps its baselines"
    );
    loner.hide().unwrap();
    let hidden = registry.measure(id_loner, H, None, &mut provider).unwrap();
    assert_eq!(
        (hidden.size.minimum(), hidden.peers.len()),
        (0, 0),
        "a hidden origin short-circuits to zero"
    );
    assert_eq!(
        registry
            .measure(id_a, H, Some(u32::MAX), &mut provider)
            .err(),
        Some(SizeGroupError::InvalidConstraint)
    );
    let failing = registry.measure(id_a, H, None, &mut |_| {
        Err(SizeGroupError::ProviderRejected("no".to_owned()))
    });
    assert_eq!(
        failing.err(),
        Some(SizeGroupError::ProviderRejected("no".to_owned()))
    );
    for widget in [a, b, loner] {
        widget.destroy();
    }
}

#[test]
fn groups_live_while_handles_or_members_hold_them_and_can_default_requeues_requests() {
    let registry = SizeGroupRegistry::new();
    let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    let weak = group.downgrade();
    let (wide, narrow) = (leaf("wide", 40, 5), leaf("narrow", 15, 5));
    group.add_widget(&wide).unwrap();
    group.add_widget(&narrow).unwrap();
    drop(group);
    assert!(weak.upgrade().is_some(), "members keep the group alive");
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    row.widget().show().unwrap();
    row.add(owned(&narrow)).unwrap();
    assert_eq!(
        width_of(&row.widget()),
        (40, 40),
        "the box sees the grouped request"
    );
    narrow.set_can_default(true).unwrap();
    assert_eq!(
        width_of(&narrow),
        (40, 40),
        "can-default keeps the grouped request"
    );
    wide.destroy();
    assert_eq!(
        width_of(&row.widget()),
        (15, 15),
        "a destroyed peer leaves the group and invalidates the request"
    );
    row.widget().destroy();
    assert!(
        weak.upgrade().is_none(),
        "with no handle and no live member the group is gone"
    );
}
