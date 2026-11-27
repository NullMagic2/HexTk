//! Module: hex_toolkit.tests.verify_hex.h06b.objects
//! Purpose: Prove owning widget objects: frozen child snapshots under callbacks that remove
//! or re-add children, fallible traversal prefixes, public versus internal policies, show_all
//! exclusion and the weak and terminal behaviour of object records.
//! Created: 2026-11-24
//! Architecture: Real containers own real Labels through OwnedWidget records; traversal
//! callbacks mutate the container while it is being walked and record what they saw.

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::widget::{Label, WidgetError};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::{OwnedWidget, WidgetChildrenPolicy, WidgetForeachError};
use hex_toolkit::window::Window;
use std::cell::RefCell;

fn labelled(text: &str) -> (Label, OwnedWidget) {
    let label = Label::new(text);
    let object = OwnedWidget::new(label.clone());
    (label, object)
}

fn text(object: &OwnedWidget) -> String {
    object
        .downcast_ref::<Label>()
        .map(|label| label.text())
        .unwrap_or_default()
}

#[test]
fn foreach_walks_a_frozen_snapshot_skipping_children_removed_by_callbacks() {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let owner = OwnedWidget::new(column.clone());
    let objects: Vec<_> = ["a", "b", "c", "d"]
        .iter()
        .map(|name| labelled(name).1)
        .collect();
    for object in &objects {
        column.pack_start(object.clone(), false, false, 0).unwrap();
    }
    let seen = RefCell::new(Vec::new());
    let (_, late) = labelled("late");
    owner
        .foreach(|child| {
            let name = text(child);
            seen.borrow_mut().push(name.clone());
            if name == "a" {
                objects[2].remove_from_parent().unwrap();
                column.pack_start(late.clone(), false, false, 0).unwrap();
            }
            if name == "b" {
                child.remove_from_parent().unwrap();
            }
        })
        .unwrap();
    assert_eq!(
        *seen.borrow(),
        ["a", "b", "d"],
        "the removed c is skipped, removing the current child is allowed, late is not visited"
    );
    let remaining: Vec<_> = owner.children().unwrap().iter().map(text).collect();
    assert_eq!(remaining, ["a", "d", "late"]);
    let visited = RefCell::new(0);
    let stopped = owner.try_foreach(|child| {
        *visited.borrow_mut() += 1;
        if text(child) == "d" {
            Err("stop")
        } else {
            Ok(())
        }
    });
    assert!(matches!(stopped, Err(WidgetForeachError::Callback("stop"))));
    assert_eq!(
        *visited.borrow(),
        2,
        "the error ends traversal after the successful prefix"
    );
    assert_eq!(
        owner.children().unwrap().len(),
        3,
        "no rollback of earlier visits"
    );
    let (stranger, stranger_object) = labelled("x");
    assert!(
        stranger_object.children().unwrap().is_empty(),
        "leaves have no children"
    );
    assert!(
        stranger_object.remove_from_parent().is_ok(),
        "removing an unparented body is a no-op"
    );
    column.widget().destroy();
    assert!(matches!(owner.children(), Err(WidgetError::Destroyed)));
    assert!(matches!(
        owner.try_foreach(|_| Ok::<(), ()>(())),
        Err(WidgetForeachError::Children(WidgetError::Destroyed))
    ));
    assert!(
        objects[0].widget_state().is_destroyed(),
        "children die with the box"
    );
    drop(stranger);
}

#[test]
fn public_and_internal_policies_differ_only_where_classes_own_internals() {
    let window = Window::new();
    let (_, content) = labelled("content");
    let bar = HeaderBar::new().unwrap();
    let bar_object = OwnedWidget::new(bar.clone());
    window.set_child(Some(&content)).unwrap();
    window.set_titlebar(Some(&bar_object)).unwrap();
    let owner = OwnedWidget::new(window.clone());
    let public = owner
        .children_with_policy(WidgetChildrenPolicy::Public)
        .unwrap();
    let all = owner
        .children_with_policy(WidgetChildrenPolicy::All)
        .unwrap();
    assert!(public[0].shares_object_with(&content) && public[1].shares_object_with(&bar_object));
    assert!(all.len() >= public.len(), "internals only add children");
    assert!(
        all[0].shares_object_with(&content),
        "content first in both policies"
    );
    let header_public = bar_object.children().unwrap();
    let header_all = bar_object.all_children().unwrap();
    assert!(
        header_public.is_empty(),
        "the builtin title is internal to the HeaderBar"
    );
    assert_eq!(
        header_all.len(),
        1,
        "forall reaches the builtin display box"
    );
    let seen = RefCell::new(0);
    bar_object.forall(|_| *seen.borrow_mut() += 1).unwrap();
    assert_eq!(*seen.borrow(), 1);
    window.widget().destroy();
    assert!(owner.all_children().is_err());
}

#[test]
fn show_all_skips_no_show_all_subtrees_and_records_are_weak_and_terminal() {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let owner = OwnedWidget::new(column.clone());
    let (shown, shown_object) = labelled("shown");
    let inner = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let inner_object = OwnedWidget::new(inner.clone());
    let (nested, nested_object) = labelled("nested");
    inner.pack_start(nested_object, false, false, 0).unwrap();
    inner.widget().set_no_show_all(true).unwrap();
    column
        .pack_start(shown_object.clone(), false, false, 0)
        .unwrap();
    column
        .pack_start(inner_object.clone(), false, false, 0)
        .unwrap();
    owner.show_all().unwrap();
    assert!(column.widget().is_visible() && shown.widget().is_visible());
    assert!(
        !inner.widget().is_visible() && !nested.widget().is_visible(),
        "a no-show-all subtree stays hidden"
    );
    inner_object.show_all_default().unwrap();
    assert!(
        inner.widget().is_visible() && nested.widget().is_visible(),
        "the default policy ignores the root's own no-show-all"
    );
    assert!(
        shown_object.downcast_ref::<WidgetBox>().is_none(),
        "checked concrete reads"
    );
    let weak = shown_object.downgrade();
    assert!(
        weak.upgrade()
            .is_some_and(|object| object.shares_object_with(&shown_object))
    );
    let (_, temporary) = labelled("temporary");
    let temporary_weak = temporary.downgrade();
    drop(temporary);
    assert!(
        temporary_weak.upgrade().is_none(),
        "weak records do not own bodies"
    );
    column.widget().destroy();
    assert!(matches!(owner.show_all(), Err(WidgetError::Destroyed)));
    assert!(shown.widget().is_destroyed());
    assert!(
        weak.upgrade().is_some(),
        "the caller's strong record keeps the destroyed body"
    );
    assert_eq!(shown.text(), "shown", "destroyed bodies keep their state");
}
