//! Module: hex_toolkit.tests.verify_hex.h07b.groups
//! Purpose: Verify size-group membership order, duplicate adds, destroyed-member cleanup and
//! explicit group removal, and the revealer's caller-frame timeline, gates and terminal destroy.
//! Created: 2026-11-24
//! Architecture: Groups live in one explicit registry with support Leaf members; the revealer
//! is driven by explicit caller nanoseconds, so its positions follow the ease-out cubic exactly.

use crate::hex_h07_support::{Log, leaf, owned};
use hex_toolkit::revealer::{Revealer, RevealerError};
use hex_toolkit::size_group::{
    SizeGroupChangeKind, SizeGroupError, SizeGroupMode, SizeGroupRegistry,
};
use hex_toolkit::widget::WidgetError;

const MS: u64 = 1_000_000;

#[test]
fn size_groups_keep_newest_first_members_and_forget_destroyed_widgets() {
    let registry = SizeGroupRegistry::new();
    let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    let log = Log::default();
    let sink = log.clone();
    group
        .connect_changed(move |kind| sink.push(format!("{kind:?}")))
        .unwrap();
    let (a, b) = (leaf("a", 10, 10), leaf("b", 20, 10));
    let id_a = group.add_widget(&a).unwrap();
    let id_b = group.add_widget(&b).unwrap();
    assert_eq!(group.members().unwrap(), [id_b, id_a], "newest first");
    assert_eq!(
        group.add_widget(&a).unwrap(),
        id_a,
        "a duplicate add keeps the identity"
    );
    assert_eq!(group.members().unwrap(), [id_b, id_a], "and the order");
    assert_eq!(
        log.take(),
        [
            format!("{:?}", SizeGroupChangeKind::MemberAdded(id_a)),
            format!("{:?}", SizeGroupChangeKind::MemberAdded(id_b))
        ],
        "the duplicate add emits nothing"
    );
    group.set_mode(SizeGroupMode::Vertical).unwrap();
    group.set_mode(SizeGroupMode::Vertical).unwrap();
    group.set_ignore_hidden(true).unwrap();
    assert_eq!(
        log.take(),
        ["Mode", "IgnoreHidden"],
        "equal writes are silent"
    );
    let dead = leaf("dead", 1, 1);
    dead.destroy();
    assert_eq!(
        group.add_widget(&dead),
        Err(SizeGroupError::DestroyedWidget)
    );
    b.destroy();
    assert_eq!(
        group.members().unwrap(),
        [id_a],
        "a destroyed member is forgotten"
    );
    assert_eq!(
        registry.widget(id_b).err(),
        Some(SizeGroupError::UnknownWidget)
    );
    assert_eq!(
        group.remove_widget(id_b),
        Err(SizeGroupError::UnknownWidget)
    );
    let other = registry.create_group(SizeGroupMode::Both).unwrap();
    assert_eq!(other.remove_widget(id_a), Err(SizeGroupError::NotMember));
    log.take();
    let weak = group.downgrade();
    drop(group);
    let group = weak.upgrade().expect("the registry keeps the group alive");
    assert_eq!(group.mode().unwrap(), SizeGroupMode::Vertical);
    assert!(group.ignore_hidden().unwrap());
    group.remove_widget(id_a).unwrap();
    assert_eq!(
        log.take(),
        [format!("{:?}", SizeGroupChangeKind::MemberRemoved(id_a))]
    );
    assert!(group.members().unwrap().is_empty());
    assert!(
        registry.widget(id_a).is_ok(),
        "removing the edge keeps the registration"
    );
    a.destroy();
    assert_eq!(
        registry.widget(id_a).err(),
        Some(SizeGroupError::UnknownWidget)
    );
}

#[test]
fn revealer_timelines_ease_on_caller_frames_and_stop_at_unmap_and_destroy() {
    let revealer = Revealer::new();
    revealer.widget().show().unwrap();
    let child = leaf("child", 10, 10);
    revealer.set_child(Some(owned(&child))).unwrap();
    assert!(!revealer.child_revealed() && !revealer.reveal_child());
    revealer.set_mapped(true).unwrap();
    revealer.set_transition_duration(100).unwrap();
    revealer.set_reveal_child(true).unwrap();
    let snapshot = revealer.snapshot();
    assert!(
        snapshot.animation.is_some() && snapshot.position == 0.0,
        "a mapped reveal animates"
    );
    assert!(!revealer.child_revealed(), "not revealed before the end");
    revealer.advance_frame(10 * MS).unwrap();
    assert_eq!(
        revealer.snapshot().position,
        0.0,
        "the first frame only anchors"
    );
    revealer.advance_frame(60 * MS).unwrap();
    assert_eq!(
        revealer.snapshot().position,
        0.875,
        "ease-out cubic at half time"
    );
    revealer.set_transition_duration(1000).unwrap();
    revealer.advance_frame(110 * MS).unwrap();
    assert_eq!(
        revealer.snapshot().position,
        1.0,
        "the running tracker kept its 100 ms"
    );
    assert!(revealer.child_revealed());
    assert_eq!(
        revealer.advance_frame(100 * MS),
        Err(RevealerError::TimeWentBackwards)
    );
    revealer.advance_frame(111 * MS).unwrap();
    assert!(
        revealer.snapshot().animation.is_none(),
        "iteration past one ends the tracker"
    );
    revealer.set_reveal_child(false).unwrap();
    revealer.advance_frame(200 * MS).unwrap();
    revealer.advance_frame(300 * MS).unwrap();
    let position = revealer.snapshot().position;
    assert!(
        position > 0.0 && position < 1.0,
        "a 1000 ms conceal is underway: {position}"
    );
    assert!(
        revealer.child_revealed(),
        "an unfinished conceal still reads revealed"
    );
    revealer.set_mapped(false).unwrap();
    let unmapped = revealer.snapshot();
    assert_eq!(
        (unmapped.position, unmapped.animation.is_some()),
        (0.0, false),
        "unmap snaps to the target"
    );
    assert!(!revealer.child_revealed());
    revealer.set_reveal_child(true).unwrap();
    assert_eq!(revealer.snapshot().position, 1.0, "unmapped reveals jump");
    revealer.widget().hide().unwrap();
    assert_eq!(
        revealer.set_mapped(true),
        Err(RevealerError::CannotMapHidden)
    );
    revealer.widget().show().unwrap();
    revealer.set_mapped(true).unwrap();
    revealer.set_reveal_child(false).unwrap();
    revealer.advance_frame(400 * MS).unwrap();
    revealer.widget().destroy();
    assert!(child.is_destroyed(), "the child dies with the revealer");
    let destroyed = Err(RevealerError::Widget(WidgetError::Destroyed));
    assert_eq!(
        revealer.set_reveal_child(true),
        destroyed,
        "set_reveal_child after destroy"
    );
    assert_eq!(
        revealer.advance_frame(500 * MS),
        destroyed,
        "advance_frame after destroy"
    );
    let _ = revealer.set_transition_duration(5);
    assert_eq!(
        revealer.transition_duration(),
        1000,
        "destroyed revealers keep their properties"
    );
    assert!(!revealer.reveal_child());
}
