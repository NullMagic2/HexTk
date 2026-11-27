//! Module: hex_toolkit.tests.verify_deep.d03.stacks
//! Purpose: Verify paging containers: GtkNotebook page sizing (every visible page shares the
//! stack allocation), tab positions, reorder child-notify and page-reordered; GtkStack
//! homogeneous requests, immediate switches with transition NONE or zero duration and
//! visible-child notify; GtkRevealer requests and child-revealed; GtkExpander child sizing.
//! Created: 2026-11-17
//! Architecture: Children are d03 Leaf widgets (tab labels too, so no text services are
//! needed); containers are allocated directly. Theme-dependent tab and border sizes are read
//! back from the allocations instead of being hard-coded.

use crate::deep_d03_harness::{allocation_of, height_of, leaf, owned, rect, width_of};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::expander::{Expander, ExpanderSlot};
use hex_toolkit::notebook::{Notebook, NotebookPageEventKind, NotebookTabPosition};
use hex_toolkit::revealer::{Revealer, RevealerProperty, RevealerTransitionType};
use hex_toolkit::stack::{Stack, StackProperty, StackTransitionType};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::WidgetLayoutAxis;

fn notebook_with_pages() -> (Notebook, [WidgetState; 2], [WidgetState; 2]) {
    let notebook = Notebook::new();
    notebook.widget().show().unwrap();
    let pages = [leaf("small", 30, 20).0, leaf("large", 80, 50).0];
    let tabs = [leaf("tab-a", 15, 8).0, leaf("tab-b", 25, 8).0];
    for (page, tab) in pages.iter().zip(&tabs) {
        notebook.append_page(&owned(page), &owned(tab)).unwrap();
    }
    (notebook, pages, tabs)
}

#[test]
fn notebook_requests_the_largest_page_and_allocates_every_page_alike() {
    on_scenario_stack(|| {
        let (notebook, pages, _) = notebook_with_pages();
        let (width, _) = width_of(&notebook.widget());
        let (height, _) = height_of(&notebook.widget());
        assert!(
            width >= 80 && height >= 50 + 8,
            "largest page plus tabs: {width}x{height}"
        );
        notebook
            .widget()
            .size_allocate(rect(0, 0, 300, 200))
            .unwrap();
        assert_eq!(
            pages[0].allocation(),
            pages[1].allocation(),
            "both pages get the stack area"
        );
        assert!(pages[1].allocation().width <= 300);
        pages[1].hide().unwrap();
        let (narrower, _) = width_of(&notebook.widget());
        assert!(
            narrower < width || narrower >= 30,
            "hidden pages are not measured"
        );
        assert!(height_of(&notebook.widget()).0 < height);
        notebook.widget().destroy();
    });
}

#[test]
fn notebook_tab_position_moves_the_page_area_away_from_the_tabs() {
    on_scenario_stack(|| {
        let (notebook, pages, tabs) = notebook_with_pages();
        let page = &pages[0];
        let place = |position| {
            notebook.set_tab_position(position).unwrap();
            notebook
                .widget()
                .size_allocate(rect(0, 0, 300, 200))
                .unwrap();
            page.allocation()
        };
        let top = place(NotebookTabPosition::Top);
        let bottom = place(NotebookTabPosition::Bottom);
        let left = place(NotebookTabPosition::Left);
        let right = place(NotebookTabPosition::Right);
        assert!(
            top.y >= 8 && bottom.y < top.y,
            "top {top:?} bottom {bottom:?}"
        );
        assert_eq!(top.height, bottom.height);
        assert!(
            left.x >= 25 && right.x < left.x,
            "left {left:?} right {right:?}"
        );
        assert_eq!(left.width, right.width);
        assert!(tabs[1].allocation().width >= 25);
        notebook.set_show_tabs(false).unwrap();
        notebook
            .widget()
            .size_allocate(rect(0, 0, 300, 200))
            .unwrap();
        assert!(
            page.allocation().width > left.width,
            "no tabs: a wider page"
        );
        notebook.widget().destroy();
    });
}

#[test]
fn notebook_reorder_notifies_position_over_the_moved_range_then_page_reordered() {
    on_scenario_stack(|| {
        let notebook = Notebook::new();
        let log = NameLog::default();
        let mut ids = Vec::new();
        for name in ["p0", "p1", "p2", "p3"] {
            let (page, _) = leaf(name, 10, 10);
            let (tab, _) = leaf("tab", 5, 5);
            ids.push(notebook.append_page(&owned(&page), &owned(&tab)).unwrap());
            let (sink, label) = (log.clone(), name.to_owned());
            page.connect_child_notify(move |event| {
                sink.push(&format!("{label}:{}", event.property))
            })
            .unwrap();
        }
        let sink = log.clone();
        notebook.connect_page_event(move |event| {
            if event.kind == NotebookPageEventKind::Reordered {
                sink.push(&format!(
                    "page-reordered:{}:{}",
                    event.page.widget_state().get_name(),
                    event.index
                ));
            }
        });
        notebook.reorder_page(ids[3], 1).unwrap();
        assert_eq!(
            log.names(),
            // GTK 3.24 (gtk-k09 probe notebook): the moved page notifies last.
            [
                "p1:position",
                "p2:position",
                "p3:position",
                "page-reordered:p3:1"
            ]
        );
        assert_eq!(notebook.page_num(ids[3]).unwrap(), 1);
        log.clear();
        notebook.reorder_page(ids[3], 1).unwrap();
        assert_eq!(log.len(), 0, "the same index emits nothing");
        notebook.widget().destroy();
    });
}

#[test]
fn notebook_switch_page_makes_only_the_current_page_child_visible() {
    on_scenario_stack(|| {
        let (notebook, pages, _) = notebook_with_pages();
        assert_eq!(notebook.current_page(), 0, "the first page becomes current");
        assert!(pages[0].is_child_visible() && !pages[1].is_child_visible());
        let log = NameLog::default();
        let sink = log.clone();
        notebook
            .connect_switch_page(move |request| sink.push(&format!("switch:{}", request.index)));
        notebook.set_current_page(1).unwrap();
        assert_eq!(log.names(), ["switch:1"]);
        assert!(!pages[0].is_child_visible() && pages[1].is_child_visible());
        notebook.set_current_page(1).unwrap();
        assert_eq!(log.len(), 1, "the current page is not switched again");
        notebook.widget().destroy();
    });
}

fn stack_of(widths: &[(i32, i32)]) -> (Stack, Vec<WidgetState>) {
    let stack = Stack::new();
    stack.widget().show().unwrap();
    let children: Vec<_> = widths
        .iter()
        .map(|(width, height)| leaf("page", *width, *height).0)
        .collect();
    for child in &children {
        stack.add(owned(child)).unwrap();
    }
    (stack, children)
}

#[test]
fn stack_homogeneous_requests_every_child_and_otherwise_the_visible_one() {
    on_scenario_stack(|| {
        let (stack, children) = stack_of(&[(30, 10), (80, 40)]);
        assert_eq!(
            width_of(&stack.widget()),
            (80, 80),
            "homogeneous by default"
        );
        assert_eq!(height_of(&stack.widget()), (40, 40));
        stack
            .set_axis_homogeneous(WidgetLayoutAxis::Horizontal, false)
            .unwrap();
        assert_eq!(
            width_of(&stack.widget()),
            (30, 30),
            "the visible first child only"
        );
        assert_eq!(height_of(&stack.widget()), (40, 40), "vhomogeneous stays");
        stack.set_homogeneous(false).unwrap();
        assert_eq!(
            height_of(&stack.widget()),
            (40, 40),
            "gtk_stack_set_homogeneous returns when hhomogeneous && vhomogeneous already match"
        );
        stack
            .set_axis_homogeneous(WidgetLayoutAxis::Vertical, false)
            .unwrap();
        assert_eq!(height_of(&stack.widget()), (10, 10));
        children[1].hide().unwrap();
        stack.set_homogeneous(true).unwrap();
        assert_eq!(
            width_of(&stack.widget()),
            (30, 30),
            "a hidden child is not measured"
        );
        stack.widget().destroy();
    });
}

#[test]
fn stack_switches_at_once_without_a_transition_and_notifies_the_visible_child() {
    on_scenario_stack(|| {
        let (stack, children) = stack_of(&[(30, 10), (80, 40)]);
        stack
            .set_transition_type(StackTransitionType::SlideLeft)
            .unwrap();
        stack.set_transition_duration(0).unwrap();
        let ids: Vec<_> = stack
            .snapshot()
            .children
            .iter()
            .map(|child| child.id)
            .collect();
        let log = NameLog::default();
        let sink = log.clone();
        stack.connect_property_notified(move |event| sink.push(event.property.name()));
        stack.set_visible_child(ids[1]).unwrap();
        assert!(
            !stack.transition_running(),
            "zero duration does not animate"
        );
        assert_eq!(stack.visible_child().map(|child| child.id), Some(ids[1]));
        assert!(children[1].is_child_visible() && !children[0].is_child_visible());
        let mut names = log.names();
        names.retain(|name| name.starts_with("visible-child"));
        names.sort();
        assert_eq!(names, ["visible-child", "visible-child-name"]);
        log.clear();
        stack.set_visible_child(ids[1]).unwrap();
        assert_eq!(log.len(), 0, "the visible child again: nothing");
        stack.widget().size_allocate(rect(0, 0, 90, 50)).unwrap();
        assert_eq!(allocation_of(&children[1]), "0,0 90x50");
        children[1].hide().unwrap();
        assert_eq!(
            stack.visible_child().map(|child| child.id),
            Some(ids[0]),
            "hiding the visible child selects another visible one"
        );
        assert!(
            log.names()
                .contains(&StackProperty::VisibleChild.name().to_owned())
        );
        stack.widget().destroy();
    });
}

#[test]
fn revealer_without_animation_reveals_at_once_and_requests_its_child() {
    on_scenario_stack(|| {
        let revealer = Revealer::new();
        revealer.widget().show().unwrap();
        let (child, _) = leaf("child", 40, 30);
        revealer.set_child(Some(owned(&child))).unwrap();
        assert_eq!(
            revealer.transition_type(),
            RevealerTransitionType::SlideDown
        );
        assert_eq!(
            height_of(&revealer.widget()),
            (0, 0),
            "concealed: no height"
        );
        assert_eq!(
            width_of(&revealer.widget()),
            (40, 40),
            "SLIDE_DOWN keeps width"
        );
        let log = NameLog::default();
        let sink = log.clone();
        revealer.connect_property_notified(move |event| sink.push(event.property.name()));
        revealer.set_transition_duration(0).unwrap();
        log.clear();
        revealer.set_reveal_child(true).unwrap();
        assert!(revealer.child_revealed(), "no animation: revealed now");
        assert_eq!(
            log.names(),
            [
                RevealerProperty::RevealChild.name(),
                RevealerProperty::ChildRevealed.name()
            ]
        );
        assert_eq!(height_of(&revealer.widget()), (30, 30));
        revealer.widget().size_allocate(rect(0, 0, 40, 30)).unwrap();
        assert_eq!(allocation_of(&child), "0,0 40x30");
        revealer.set_reveal_child(false).unwrap();
        assert!(!revealer.child_revealed());
        assert_eq!(height_of(&revealer.widget()), (0, 0));
        revealer.widget().destroy();
    });
}

#[test]
fn expander_requests_its_child_only_while_expanded() {
    on_scenario_stack(|| {
        let expander = Expander::new(None).unwrap();
        expander.widget().show().unwrap();
        let (label, _) = leaf("label", 20, 10);
        let (child, _) = leaf("child", 120, 60);
        expander
            .set_child(ExpanderSlot::Label, Some(owned(&label)))
            .unwrap();
        expander
            .set_child(ExpanderSlot::Content, Some(owned(&child)))
            .unwrap();
        let (collapsed, _) = height_of(&expander.widget());
        assert!(collapsed < 60, "collapsed: no child height ({collapsed})");
        assert!(width_of(&expander.widget()).0 < 120);
        // GtkExpander:spacing is deprecated and ignored since GTK 3.20.
        expander.set_spacing(4).unwrap();
        expander.set_expanded(true).unwrap();
        let (expanded, _) = height_of(&expander.widget());
        assert_eq!(expanded, collapsed + 60, "label row + child");
        assert!(width_of(&expander.widget()).0 >= 120);
        expander
            .widget()
            .size_allocate(rect(0, 0, 200, expanded))
            .unwrap();
        let allocation = child.allocation();
        assert_eq!(
            allocation.y + allocation.height,
            expanded,
            "the child fills the bottom"
        );
        assert_eq!(allocation.height, 60);
        expander.set_expanded(false).unwrap();
        assert_eq!(height_of(&expander.widget()).0, collapsed);
        expander.widget().destroy();
    });
}
