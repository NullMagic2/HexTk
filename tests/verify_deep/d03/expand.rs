//! Module: hex_toolkit.tests.verify_deep.d03.expand
//! Purpose: Verify hexpand/vexpand: compute_expand propagation from children through
//! GtkContainer's compute_expand, hexpand-set overrides, queue_compute_expand after a child
//! changes or is shown/hidden, the notify set of gtk_widget_set_expand and its use by Box.
//! Created: 2026-11-17
//! Architecture: Boxes hold d03 Leaf children. GTK caches computed expand per widget until
//! gtk_widget_queue_compute_expand marks the ancestry; a hidden widget never expands.

use crate::deep_d03_harness::{allocation_of, horizontal, leaf, notify_log, owned, rect, vertical};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::widget::WidgetPropertyValue;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;

fn sorted(log: &NameLog) -> Vec<String> {
    let mut names = log.names();
    names.sort();
    names
}

#[test]
fn a_child_hexpand_propagates_to_the_parent_until_the_child_hides() {
    on_scenario_stack(|| {
        let parent = WidgetBox::new(BoxOrientation::Vertical, 0);
        let (child, _) = leaf("child", 10, 10);
        parent.add(owned(&child)).unwrap();
        parent.widget().show().unwrap();
        assert!(!parent.widget().compute_expand(horizontal()).unwrap());
        child.set_expand(horizontal(), true).unwrap();
        assert!(parent.widget().compute_expand(horizontal()).unwrap());
        assert!(!parent.widget().compute_expand(vertical()).unwrap());
        assert!(
            !parent.widget().horizontal_expand(),
            "the parent's own hexpand property stays false"
        );
        child.hide().unwrap();
        assert!(
            !parent.widget().compute_expand(horizontal()).unwrap(),
            "hiding the child recomputes the parent"
        );
        child.show().unwrap();
        assert!(parent.widget().compute_expand(horizontal()).unwrap());
        parent.widget().destroy();
    });
}

#[test]
fn an_explicit_parent_expand_overrides_its_children_until_unset() {
    on_scenario_stack(|| {
        let parent = WidgetBox::new(BoxOrientation::Vertical, 0);
        let (child, _) = leaf("child", 10, 10);
        parent.add(owned(&child)).unwrap();
        parent.widget().show().unwrap();
        child.set_expand(vertical(), true).unwrap();
        parent.widget().set_expand(vertical(), false).unwrap();
        assert!(!parent.widget().compute_expand(vertical()).unwrap());
        assert!(parent.widget().vertical_expand_set());
        parent
            .widget()
            .set_expand_override(vertical(), false)
            .unwrap();
        assert!(
            parent.widget().compute_expand(vertical()).unwrap(),
            "without vexpand-set the children decide again"
        );
        let (lone, _) = leaf("lone", 1, 1);
        lone.set_expand(horizontal(), true).unwrap();
        lone.hide().unwrap();
        assert!(
            !lone.compute_expand(horizontal()).unwrap(),
            "hidden never expands"
        );
        parent.widget().destroy();
        lone.destroy();
    });
}

#[test]
fn set_expand_notifies_the_flag_its_set_bit_and_expand_when_both_flip() {
    on_scenario_stack(|| {
        let (widget, _) = leaf("leaf", 10, 10);
        let log = NameLog::default();
        notify_log(
            &widget,
            &["hexpand", "hexpand-set", "vexpand", "vexpand-set", "expand"],
            &log,
        );
        widget.set_expand(horizontal(), true).unwrap();
        assert_eq!(sorted(&log), ["hexpand", "hexpand-set"]);
        log.clear();
        widget.set_expand(vertical(), true).unwrap();
        assert_eq!(
            sorted(&log),
            ["expand", "vexpand", "vexpand-set"],
            "hexpand && vexpand became true"
        );
        log.clear();
        widget.set_expand(vertical(), true).unwrap();
        assert_eq!(
            log.len(),
            0,
            "an equal expand with expand-set notifies nothing"
        );
        widget.set_expand_override(horizontal(), false).unwrap();
        assert_eq!(log.names(), ["hexpand-set"], "hexpand keeps its value");
        log.clear();
        widget.set_expand(horizontal(), false).unwrap();
        assert_eq!(sorted(&log), ["expand", "hexpand", "hexpand-set"]);
        assert!(matches!(
            widget.property("expand"),
            Some(WidgetPropertyValue::Bool(false))
        ));
        widget.destroy();
    });
}

#[test]
fn a_grandchild_change_recomputes_every_ancestor() {
    on_scenario_stack(|| {
        let outer = WidgetBox::new(BoxOrientation::Vertical, 0);
        let inner = WidgetBox::new(BoxOrientation::Vertical, 0);
        let (leaf_widget, _) = leaf("leaf", 10, 10);
        inner.add(owned(&leaf_widget)).unwrap();
        outer.add(OwnedWidget::new(inner.clone())).unwrap();
        inner.widget().show().unwrap();
        outer.widget().show().unwrap();
        assert!(!outer.widget().compute_expand(vertical()).unwrap());
        leaf_widget.set_expand(vertical(), true).unwrap();
        assert!(outer.widget().compute_expand(vertical()).unwrap());
        assert!(inner.widget().compute_expand(vertical()).unwrap());
        leaf_widget.set_expand(vertical(), false).unwrap();
        assert!(!outer.widget().compute_expand(vertical()).unwrap());
        leaf_widget.set_expand_override(vertical(), false).unwrap();
        leaf_widget.set_expand(vertical(), true).unwrap();
        inner.widget().hide().unwrap();
        assert!(
            !outer.widget().compute_expand(vertical()).unwrap(),
            "a hidden middle container stops propagation"
        );
        outer.widget().destroy();
    });
}

#[test]
fn a_box_gives_extra_space_to_a_child_that_computes_expand() {
    on_scenario_stack(|| {
        let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
        let (first, _) = leaf("first", 20, 10);
        let (second, _) = leaf("second", 20, 10);
        row.add(owned(&first)).unwrap();
        row.add(owned(&second)).unwrap();
        row.widget().show().unwrap();
        second.set_expand(horizontal(), true).unwrap();
        assert!(
            !row.query_child_packing(row.snapshot().children[1].id)
                .unwrap()
                .expand,
            "the packing expand stays false"
        );
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!(allocation_of(&first), "0,0 20x10");
        assert_eq!(allocation_of(&second), "20,0 80x10");
        second.set_expand(horizontal(), false).unwrap();
        row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
        assert_eq!(allocation_of(&second), "20,0 20x10", "no expanding child");
        row.widget().destroy();
    });
}
