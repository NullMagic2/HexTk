//! Module: hex_toolkit.tests.verify_smoke.s05.stacks
//! Purpose: Smoke Revealer, Stack, StackSwitcher, StackSidebar, Separator, HSeparator and
//! VSeparator.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle; Revealer and Stack report
//! notifications through their property-notified signals, StackSwitcher through widget notify
//! and StackSidebar through its changed signal. The sidebar's scrolled list maps with visible
//! scrollbars, which depends on the CSS scrollbar request.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::revealer::{
    DEFAULT_REVEALER_DURATION_MS, Revealer, RevealerError, RevealerProperty, RevealerPropertyValue,
    RevealerTransitionType,
};
use hex_toolkit::separator::{HSeparator, Separator, VSeparator};
use hex_toolkit::stack::{
    DEFAULT_STACK_DURATION_MS, Stack, StackError, StackProperty, StackPropertyValue,
    StackTransitionType,
};
use hex_toolkit::stack_sidebar::StackSidebar;
use hex_toolkit::stack_switcher::{
    DEFAULT_STACK_SWITCHER_ICON_SIZE, StackSwitcher, StackSwitcherError, StackSwitcherProperty,
};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const REVEALER_DURATION: u32 = 40;
const STACK_DURATION: u32 = 120;
const LARGE_ICON_SIZE: i32 = 6;

fn shown_label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn revealer_log(revealer: &Revealer) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    revealer.connect_property_notified(move |change| sink.push(change.property.name()));
    log
}

fn stack_log(stack: &Stack) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    stack.connect_property_notified(move |change| sink.push(change.property.name()));
    log
}

#[test]
fn revealer_defaults_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let revealer = Revealer::new();
        assert!(!revealer.reveal_child() && !revealer.child_revealed());
        assert_eq!(
            revealer.transition_type(),
            RevealerTransitionType::SlideDown
        );
        assert_eq!(revealer.transition_duration(), DEFAULT_REVEALER_DURATION_MS);
        assert!(revealer.child().is_none());

        let log = revealer_log(&revealer);
        for _ in 0..2 {
            revealer
                .set_transition_type(RevealerTransitionType::Crossfade)
                .unwrap();
            revealer.set_transition_duration(REVEALER_DURATION).unwrap();
            revealer.set_reveal_child(true).unwrap();
        }
        assert_eq!(
            revealer.transition_type(),
            RevealerTransitionType::Crossfade
        );
        assert_eq!(revealer.transition_duration(), REVEALER_DURATION);
        assert!(revealer.reveal_child());
        assert!(
            revealer.child_revealed(),
            "an unmapped revealer reveals at once"
        );
        for name in [
            "transition-type",
            "transition-duration",
            "reveal-child",
            "child-revealed",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(
            revealer.property(RevealerProperty::ChildRevealed),
            RevealerPropertyValue::Boolean(true)
        );
        assert!(matches!(
            revealer.set_property(
                RevealerProperty::ChildRevealed,
                RevealerPropertyValue::Boolean(false)
            ),
            Err(RevealerError::ReadOnlyProperty(
                RevealerProperty::ChildRevealed
            ))
        ));

        revealer.set_child(Some(shown_label("Removed"))).unwrap();
        let removed = revealer.child().expect("child admitted");
        revealer.remove(removed.id).unwrap();
        assert!(revealer.child().is_none());
        assert!(
            revealer.remove(removed.id).is_err(),
            "a removed child is unknown"
        );
        revealer.set_child(Some(shown_label("Shown"))).unwrap();
        let child = revealer.child().expect("child admitted");
        let owned = OwnedWidget::new(revealer.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        assert!(child.widget.get_mapped(), "a revealed child maps");
        host.unmap_and_destroy(&owned);
        let _ = (revealer.reveal_child(), revealer.transition_duration());
    });
}

#[test]
fn stack_defaults_pages_and_round_trips() {
    on_scenario_stack(|| {
        let stack = Stack::new();
        assert!(stack.homogeneous());
        assert!(stack.horizontal_homogeneous() && stack.vertical_homogeneous());
        assert!(!stack.interpolate_size() && !stack.transition_running());
        assert_eq!(stack.transition_type(), StackTransitionType::None);
        assert_eq!(stack.transition_duration(), DEFAULT_STACK_DURATION_MS);
        assert!(stack.visible_child().is_none() && stack.visible_child_name().is_none());

        let first = stack
            .add_named(shown_label("One"), "one".to_owned())
            .unwrap();
        let second = stack
            .add_titled(shown_label("Two"), "two".to_owned(), "Second".to_owned())
            .unwrap();
        assert_eq!(stack.visible_child().map(|child| child.id), Some(first));
        assert_eq!(stack.visible_child_name().as_deref(), Some("one"));
        let titled = stack.child_by_name("two").expect("named page");
        assert_eq!(titled.id, second);
        assert_eq!(titled.title.as_deref(), Some("Second"));
        assert!(stack.child_by_name("missing").is_none());

        let log = stack_log(&stack);
        stack.set_visible_child_name("two").unwrap();
        assert_eq!(stack.visible_child_name().as_deref(), Some("two"));
        stack
            .set_visible_child_full("one", StackTransitionType::Crossfade)
            .unwrap();
        assert_eq!(stack.visible_child().map(|child| child.id), Some(first));
        assert_eq!(stack.transition_type(), StackTransitionType::None);
        stack.set_visible_child(second).unwrap();
        assert_eq!(stack.visible_child_name().as_deref(), Some("two"));
        assert!(log.count("visible-child") >= 1 && log.count("visible-child-name") >= 1);
        assert!(matches!(
            stack.set_visible_child_name("missing"),
            Err(StackError::MissingChild)
        ));
        assert_eq!(stack.visible_child_name().as_deref(), Some("two"));

        log.clear();
        for _ in 0..2 {
            stack.set_homogeneous(false).unwrap();
            stack.set_interpolate_size(true).unwrap();
            stack
                .set_transition_type(StackTransitionType::SlideLeft)
                .unwrap();
            stack.set_transition_duration(STACK_DURATION).unwrap();
        }
        assert!(!stack.homogeneous());
        assert!(!stack.horizontal_homogeneous() && !stack.vertical_homogeneous());
        assert!(stack.interpolate_size());
        assert_eq!(stack.transition_type(), StackTransitionType::SlideLeft);
        assert_eq!(stack.transition_duration(), STACK_DURATION);
        for name in [
            "homogeneous",
            "hhomogeneous",
            "vhomogeneous",
            "interpolate-size",
            "transition-type",
            "transition-duration",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        stack
            .set_property(
                StackProperty::HorizontalHomogeneous,
                StackPropertyValue::Boolean(true),
            )
            .unwrap();
        assert!(stack.horizontal_homogeneous() && !stack.homogeneous());
        assert!(matches!(
            stack.set_property(
                StackProperty::TransitionRunning,
                StackPropertyValue::Boolean(true)
            ),
            Err(StackError::ReadOnlyProperty(
                StackProperty::TransitionRunning
            ))
        ));

        let owned = OwnedWidget::new(stack.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        let visible = stack.visible_child().expect("visible page");
        assert!(visible.widget.get_mapped(), "the visible page maps");
        assert!(!stack.child_by_name("one").unwrap().widget.get_mapped());
        stack.remove(first).unwrap();
        assert!(stack.child_by_name("one").is_none());
        host.unmap_and_destroy(&owned);
        let _ = (stack.visible_child_name(), stack.transition_duration());
    });
}

#[test]
fn stack_switcher_and_sidebar_follow_a_stack() {
    on_scenario_stack(|| {
        let stack = Stack::new();
        let first = stack
            .add_titled(shown_label("One"), "one".to_owned(), "First".to_owned())
            .unwrap();
        let second = stack
            .add_titled(shown_label("Two"), "two".to_owned(), "Second".to_owned())
            .unwrap();

        let switcher = StackSwitcher::new().unwrap();
        assert!(switcher.get_stack().is_none());
        assert_eq!(switcher.icon_size(), DEFAULT_STACK_SWITCHER_ICON_SIZE);
        let log = NameLog::default();
        let sink = log.clone();
        switcher.connect_property_notified(move |change| sink.push(change.property.name()));
        for _ in 0..2 {
            switcher.set_stack(Some(&stack)).unwrap();
            switcher.set_icon_size(LARGE_ICON_SIZE).unwrap();
        }
        assert!(switcher.get_stack().is_some());
        assert_eq!(switcher.icon_size(), LARGE_ICON_SIZE);
        assert_eq!(log.count(StackSwitcherProperty::Stack.name()), 1);
        assert_eq!(log.count(StackSwitcherProperty::IconSize.name()), 1);
        assert!(switcher.button(first).is_some() && switcher.button(second).is_some());
        assert!(matches!(
            switcher.set_icon_size(-1),
            Err(StackSwitcherError::InvalidIconSize)
        ));

        let sidebar = StackSidebar::new().unwrap();
        assert!(sidebar.get_stack().is_none());
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        sidebar.connect_changed(move |_| counter.set(counter.get() + 1));
        sidebar.set_stack(Some(&stack)).unwrap();
        sidebar.set_stack(Some(&stack)).unwrap();
        assert!(sidebar.get_stack().is_some());
        assert_eq!(changes.get(), 1, "the same stack is no change");
        assert!(sidebar.get_property("stack").unwrap().is_some());
        assert!(sidebar.get_property("missing").is_err());

        let switcher_owned = OwnedWidget::new(switcher.clone());
        OffscreenHost::cycle(&switcher_owned);
        let sidebar_owned = OwnedWidget::new(sidebar.clone());
        OffscreenHost::cycle(&sidebar_owned);
        assert!(sidebar.widget().is_destroyed());
        let _ = (
            switcher.icon_size(),
            switcher.get_stack(),
            sidebar.get_stack(),
        );

        let other = StackSwitcher::new().unwrap();
        other.set_stack(Some(&stack)).unwrap();
        other.set_stack(None).unwrap();
        assert!(other.get_stack().is_none() && other.button(first).is_none());
        let empty = StackSidebar::new().unwrap();
        empty.set_stack(Some(&stack)).unwrap();
        empty.set_stack(None).unwrap();
        assert!(empty.get_stack().is_none());
    });
}

#[test]
fn separators_orientation_and_lifecycle() {
    on_scenario_stack(|| {
        let separator = Separator::new(BoxOrientation::Vertical);
        assert_eq!(separator.orientation(), BoxOrientation::Vertical);
        assert_eq!(&*separator.widget().get_name(), "GtkSeparator");
        let notify = NameLog::watch_widget(&separator.widget());
        separator
            .set_orientation(BoxOrientation::Horizontal)
            .unwrap();
        separator
            .set_orientation(BoxOrientation::Horizontal)
            .unwrap();
        assert_eq!(notify.count("orientation"), 1);
        let horizontal = HSeparator::new();
        assert_eq!(horizontal.orientation(), BoxOrientation::Horizontal);
        assert_eq!(&*horizontal.widget().get_name(), "GtkHSeparator");
        let vertical = VSeparator::new();
        assert_eq!(vertical.orientation(), BoxOrientation::Vertical);
        assert_eq!(&*vertical.widget().get_name(), "GtkVSeparator");

        OffscreenHost::cycle(&OwnedWidget::new(separator.clone()));
        OffscreenHost::cycle(&OwnedWidget::new(horizontal.clone()));
        OffscreenHost::cycle(&OwnedWidget::new(vertical.clone()));
        for item in [&separator, &*horizontal, &*vertical] {
            assert!(item.take_class_error().is_none());
            assert!(item.widget().is_destroyed());
            let _ = item.orientation();
        }
    });
}

#[test]
fn revealer_removes_a_mapped_child_offscreen() {
    on_scenario_stack(|| {
        let revealer = Revealer::new();
        revealer.set_reveal_child(true).unwrap();
        revealer.set_child(Some(shown_label("Shown"))).unwrap();
        let owned = OwnedWidget::new(revealer.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        let child = revealer.child().expect("child admitted");
        revealer.remove(child.id).unwrap();
        assert!(revealer.child().is_none() && !child.widget.get_mapped());
        host.unmap_and_destroy(&owned);
    });
}
